//! Loss test of the client readers on loopback. Each connection gets numbered small
//! blocks with uneven gaps for a fixed time, and busy threads run beside. The reader
//! must get every byte that its sender wrote, once and in order. A gap near the read
//! wait of the client lets data come in the moment when that wait ends.
//!
//! Expected values: TCP gives the bytes of a connection in order and without loss
//! (RFC 9293); the numbered blocks are made up. No test talks to another host.

use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rtklib2_stream::Error;
use rtklib2_stream::ntrip::{NtripClient, NtripSettings};
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState};
use rtklib2_stream::tcp::TcpClientStream;

#[allow(dead_code, reason = "each block sender needs only part of the helpers")]
mod loopback;

use loopback::{accept_before, read_request, repeat_connect};

/// Connections of one reader at the same time.
const CONNECTIONS: u64 = 24;
/// A sender stops after the first block that ends at or after this time.
/// A slow system sends fewer blocks.
const SEND_TIME: Duration = Duration::from_secs(15);
/// Bytes of one block: four 4-byte numbers.
const BLOCK_SIZE: usize = 16;
/// Longest gap before a block, in microseconds.
const MAX_GAP_US: u64 = 20_000;
/// No byte for this long ends a connection: the rest is lost.
const STALL_LIMIT: Duration = Duration::from_secs(10);
/// Read wait of `NtripClient`: the wait of `TcpClientStream`, so that the gaps lie
/// on both sides of it.
const READ_WAIT: Duration = Duration::from_millis(10);
/// The busy threads stop after this time, so that a panic cannot leave them running.
const BUSY_LIMIT: Duration = Duration::from_secs(120);

/// Byte `offset` of a connection: the stream is the 4-byte numbers 0, 1, 2 and so
/// on.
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

/// Sends blocks with gaps from a seeded sequence for `SEND_TIME`, then publishes the
/// count of bytes in `total`. Gives the socket back, so that it stays open until the
/// reader has all bytes. A failed send publishes nothing.
fn send_blocks(
    mut socket: TcpStream,
    seed: u64,
    total: &OnceLock<usize>,
) -> std::io::Result<TcpStream> {
    // Without this the system joins small blocks and the gaps are lost.
    socket.set_nodelay(true)?;
    socket.set_write_timeout(Some(STALL_LIMIT))?;
    // Xorshift sequence; the state must not be 0.
    let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let start = Instant::now();
    let mut sent = 0;
    loop {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        std::thread::sleep(Duration::from_micros(random % (MAX_GAP_US + 1)));
        let bytes: [u8; BLOCK_SIZE] = std::array::from_fn(|i| byte_at(sent + i));
        socket.write_all(&bytes)?;
        sent += BLOCK_SIZE;
        if start.elapsed() >= SEND_TIME {
            break;
        }
    }
    // Only one sender sets `total`.
    let _ = total.set(sent);
    Ok(socket)
}

/// What one connection got, also when it failed.
#[derive(Default)]
struct Counts {
    bytes: usize,
    /// Reads with no data.
    empty: u64,
}

/// Reads one connection until it has the `total` bytes of its sender, and fails
/// after `stall_limit` with no byte.
fn receive(
    reader: &mut dyn Reader,
    total: &OnceLock<usize>,
    stall_limit: Duration,
    counts: &mut Counts,
) -> Result<(), String> {
    let mut buffer = [0u8; 4096];
    let mut offset = 0;
    let mut moved = Instant::now();
    let failure = |what: String, offset: usize, reader: &dyn Reader| {
        format!(
            "{what} at offset {offset} of {:?} (block {}), {}",
            total.get(),
            offset / BLOCK_SIZE,
            reader.status()
        )
    };
    while total.get().is_none_or(|&total| offset < total) {
        let count = match reader.read_some(&mut buffer) {
            Ok(count) => count,
            Err(error) => return Err(failure(error, offset, reader)),
        };
        if count == 0 {
            counts.empty += 1;
            if moved.elapsed() > stall_limit {
                return Err(failure("no more bytes".to_owned(), offset, reader));
            }
            continue;
        }
        counts.bytes += count;
        moved = Instant::now();
        for (index, &got) in buffer[..count].iter().enumerate() {
            if got != byte_at(offset) {
                let seen = &buffer[index..count.min(index + 8)];
                let what = format!("wrong bytes {seen:02x?}");
                return Err(failure(what, offset, reader));
            }
            offset += 1;
        }
    }
    match reader.read_some(&mut buffer) {
        Ok(0) if total.get() == Some(&offset) => Ok(()),
        other => Err(failure(format!("more data: {other:?}"), offset, reader)),
    }
}

/// One connection: a sender thread and the client that `open` gives.
fn connection(
    seed: u64,
    open: &(dyn Fn(SocketAddr) -> Result<Box<dyn Reader>, String> + Sync),
    accept: fn(&TcpListener) -> std::io::Result<TcpStream>,
    counts: &mut Counts,
) -> Result<(), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let total = OnceLock::new();
    std::thread::scope(|scope| {
        let total = &total;
        let sender = scope.spawn(move || send_blocks(accept(&listener)?, seed, total));
        // The client is dropped before the join, so a failed reader stops the
        // sender.
        let read =
            open(address).and_then(|mut client| receive(&mut *client, total, STALL_LIMIT, counts));
        // The socket is closed here, after the last read.
        let sent = sender
            .join()
            .map_err(|_| "sender panicked".to_owned())
            .map(|result| result.map(drop));
        read.map_err(|error| format!("{error}; sender: {sent:?}"))?;
        sent?.map_err(|error| format!("sender: {error}"))
    })
}

/// Runs `CONNECTIONS` connections at once beside busy threads and fails with the
/// text of every bad connection.
fn run(
    name: &str,
    open: &(dyn Fn(SocketAddr) -> Result<Box<dyn Reader>, String> + Sync),
    accept: fn(&TcpListener) -> std::io::Result<TcpStream>,
) {
    let start = Instant::now();
    let stop = AtomicBool::new(false);
    // Half of the cores each: the two socket tests of this file run at the same
    // time.
    let busy = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
    let results: Vec<_> = std::thread::scope(|scope| {
        for _ in 0..busy {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) && start.elapsed() < BUSY_LIMIT {
                    std::hint::spin_loop();
                }
            });
        }
        let threads: Vec<_> = (0..CONNECTIONS)
            .map(|id| {
                scope.spawn(move || {
                    let mut counts = Counts::default();
                    let result = connection(id, open, accept, &mut counts);
                    (counts, result)
                })
            })
            .collect();
        let results = threads.into_iter().map(|thread| thread.join()).collect();
        stop.store(true, Ordering::Relaxed);
        results
    });
    let mut sum = Counts::default();
    let mut failures = Vec::new();
    for (id, result) in results.into_iter().enumerate() {
        let (counts, result) =
            result.unwrap_or_else(|_| (Counts::default(), Err("thread panicked".to_owned())));
        sum.bytes += counts.bytes;
        sum.empty += counts.empty;
        if let Err(error) = result {
            failures.push(format!("connection {id}: {error}"));
        }
    }
    // Written past the capture of the test runner: what each system reached.
    let _ = writeln!(
        std::io::stderr(),
        "{name}: {CONNECTIONS} connections, {} bytes, {} empty reads, {:.1} s, {} failed",
        sum.bytes,
        sum.empty,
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
            let client = repeat_connect(|| NtripClient::connect(&settings, STALL_LIMIT))
                .map_err(|error| error.to_string())?;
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

/// Gives the bytes of `data` in small parts, then no data.
struct Given {
    data: Vec<u8>,
    taken: usize,
}

impl Reader for Given {
    fn read_some(&mut self, buffer: &mut [u8]) -> Result<usize, String> {
        let count = 40.min(buffer.len()).min(self.data.len() - self.taken);
        buffer[..count].copy_from_slice(&self.data[self.taken..self.taken + count]);
        self.taken += count;
        Ok(count)
    }

    fn status(&self) -> String {
        "given bytes".to_owned()
    }
}

// The checker of this file must see a missing and a repeated block: made-up blocks
// of a sender that wrote four of them.
#[test]
fn checker_fails_on_a_missing_or_repeated_block() {
    let check = |blocks: &[usize]| {
        let total = OnceLock::from(4 * BLOCK_SIZE);
        let data = blocks
            .iter()
            .flat_map(|block| (0..BLOCK_SIZE).map(move |i| byte_at(block * BLOCK_SIZE + i)))
            .collect();
        let mut reader = Given { data, taken: 0 };
        let stall_limit = Duration::from_millis(50);
        receive(&mut reader, &total, stall_limit, &mut Counts::default())
    };
    assert_eq!(check(&[0, 1, 2, 3]), Ok(()));
    let fails = |blocks: &[usize], text: &str| {
        let error = check(blocks).expect_err(text);
        assert!(error.starts_with(text), "{error}");
    };
    fails(&[0, 2, 3], "wrong bytes");
    fails(&[0, 1, 1, 2, 3], "wrong bytes");
    fails(&[0, 1, 2], "no more bytes");
}
