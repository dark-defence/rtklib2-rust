//! Standard input and output as byte streams.
//!
//! Port of the stdin and stdout use of C `openfile_` (an empty file path, `src/stream.c`
//! lines 608-610) and of `readfile` (lines 830-840). Known difference KD-S3 is in the
//! [module documentation of `stream`](crate::stream).
//!
//! A read of standard input blocks, so a reader thread does it and sends the blocks
//! through a bounded channel. `read` waits for the channel for the poll time at most.
//! The thread cannot be stopped while it waits for input: when the stream is dropped,
//! it ends after its next read returns.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::thread;

use crate::Error;
use crate::read_result::map_read_result;
use crate::stream::{Activity, ByteStream, POLL_TIME, StreamState};

/// Blocks that the channel of standard input holds before the reader thread waits.
/// Start value, not tested.
const CHANNEL_BLOCKS: usize = 64;

/// Size of a block that the reader thread reads. Start value, not tested.
const BLOCK_SIZE: usize = 4096;

/// Message at the end of input (KD-S3).
const END_TEXT: &str = "end of input";

/// What the reader thread sends.
enum Item {
    /// A block of bytes.
    Data(Vec<u8>),
    /// The end of input.
    End,
    /// A failed read.
    Failed(io::Error),
}

/// Standard input (or any reader) as a byte stream. Input only.
///
/// At the end of input `read` gives `Ok(0)`, the state is `Closed` and the message is
/// `end of input` (KD-S3). A failed read gives `Err`, the state `Error` and the error
/// text as message; each later read gives `Err` again (KD-S8).
pub struct StdinStream {
    receiver: Receiver<Item>,
    pending: VecDeque<u8>,
    activity: Activity,
    closed: bool,
    failure: Option<String>,
}

impl std::fmt::Debug for StdinStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StdinStream")
            .field("closed", &self.closed)
            .field("failure", &self.failure)
            .finish_non_exhaustive()
    }
}

impl StdinStream {
    /// Reads the standard input of the process.
    pub fn new() -> StdinStream {
        StdinStream::from_reader(io::stdin())
    }

    /// Reads `reader` in a thread of its own.
    pub fn from_reader<R: Read + Send + 'static>(mut reader: R) -> StdinStream {
        let (sender, receiver) = sync_channel(CHANNEL_BLOCKS);
        thread::spawn(move || {
            let mut buffer = vec![0u8; BLOCK_SIZE];
            loop {
                let item = match map_read_result(buffer.len(), reader.read(&mut buffer), END_TEXT) {
                    // A timeout, would-block or interruption: wait, then read again. A
                    // reader in non-blocking mode would spin a CPU core without the wait.
                    Ok(0) => {
                        thread::sleep(POLL_TIME);
                        continue;
                    }
                    Ok(count) => Item::Data(buffer[..count].to_vec()),
                    Err(Error::Io(error)) if error.kind() == io::ErrorKind::UnexpectedEof => {
                        Item::End
                    }
                    Err(Error::Io(error)) => Item::Failed(error),
                    Err(_) => unreachable!("map_read_result gives only Error::Io"),
                };
                let last = !matches!(item, Item::Data(_));
                // The stream is dropped: end the thread.
                if sender.send(item).is_err() || last {
                    return;
                }
            }
        });
        StdinStream {
            receiver,
            pending: VecDeque::new(),
            activity: Activity::default(),
            closed: false,
            failure: None,
        }
    }

    /// Takes one item from the channel, waiting for the poll time at most.
    fn receive(&mut self) {
        match self.receiver.recv_timeout(POLL_TIME) {
            Ok(Item::Data(block)) => self.pending.extend(block),
            Ok(Item::End) | Err(RecvTimeoutError::Disconnected) => self.closed = true,
            Ok(Item::Failed(error)) => self.failure = Some(error.to_string()),
            Err(RecvTimeoutError::Timeout) => (),
        }
    }
}

impl Default for StdinStream {
    fn default() -> Self {
        StdinStream::new()
    }
}

impl ByteStream for StdinStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if self.pending.is_empty() && !self.closed && self.failure.is_none() {
            self.receive();
        }
        if !self.pending.is_empty() {
            let count = buffer.len().min(self.pending.len());
            for (slot, byte) in buffer.iter_mut().zip(self.pending.drain(..count)) {
                *slot = byte;
            }
            self.activity.moved(count);
            return Ok(count);
        }
        match &self.failure {
            Some(text) => Err(Error::Io(io::Error::other(text.clone()))),
            None => Ok(0),
        }
    }

    fn write(&mut self, _bytes: &[u8]) -> Result<usize, Error> {
        Ok(0)
    }

    fn state(&self) -> StreamState {
        if self.failure.is_some() {
            StreamState::Error
        } else if self.closed && self.pending.is_empty() {
            StreamState::Closed
        } else {
            self.activity.state(StreamState::Connected)
        }
    }

    fn message(&self) -> Option<String> {
        if let Some(text) = &self.failure {
            Some(text.clone())
        } else if self.closed && self.pending.is_empty() {
            Some(END_TEXT.to_owned())
        } else {
            None
        }
    }
}

/// Standard output (or any writer) as a byte stream. Output only.
///
/// Every block is written and flushed, so no bytes stay in a buffer of the program.
pub struct StdoutStream {
    writer: Box<dyn Write + Send>,
    activity: Activity,
}

impl std::fmt::Debug for StdoutStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StdoutStream").finish_non_exhaustive()
    }
}

impl StdoutStream {
    /// Writes to the standard output of the process.
    pub fn new() -> StdoutStream {
        StdoutStream::from_writer(io::stdout())
    }

    /// Writes to `writer`.
    pub fn from_writer<W: Write + Send + 'static>(writer: W) -> StdoutStream {
        StdoutStream {
            writer: Box::new(writer),
            activity: Activity::default(),
        }
    }
}

impl Default for StdoutStream {
    fn default() -> Self {
        StdoutStream::new()
    }
}

impl ByteStream for StdoutStream {
    fn read(&mut self, _buffer: &mut [u8]) -> Result<usize, Error> {
        Ok(0)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.writer.write_all(bytes)?;
        self.writer.flush()?;
        self.activity.moved(bytes.len());
        Ok(bytes.len())
    }

    fn state(&self) -> StreamState {
        self.activity.state(StreamState::Connected)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::*;

    const DEADLINE: Duration = Duration::from_secs(5);

    // Rule 8: a reader on 10 bytes: the bytes, then `Ok(0)`, `Closed`, `end of input`.
    #[test]
    fn stdin_end_of_input_is_closed() {
        let data: Vec<u8> = (100..110).collect();
        let mut stream = StdinStream::from_reader(Cursor::new(data.clone()));
        let mut received = Vec::new();
        let mut buffer = [0u8; 4];
        let start = Instant::now();
        while stream.state() != StreamState::Closed {
            assert!(start.elapsed() < DEADLINE, "no end of input");
            let count = stream.read(&mut buffer).unwrap();
            received.extend_from_slice(&buffer[..count]);
        }
        assert_eq!(received, data);
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.state(), StreamState::Closed);
        assert_eq!(stream.message().as_deref(), Some("end of input"));
    }

    // Rule 8: a pipe with no bytes and its writer open: `Ok(0)` and `Connected`; the
    // read gives the bytes that come later; the end shows when the writer closes.
    #[test]
    fn stdin_pipe_without_data_is_not_an_end() {
        let (reader, mut writer) = io::pipe().unwrap();
        let mut stream = StdinStream::from_reader(reader);
        let mut buffer = [0u8; 8];
        for _ in 0..3 {
            assert_eq!(stream.read(&mut buffer).unwrap(), 0);
            assert_eq!(stream.state(), StreamState::Connected);
            assert_eq!(stream.message(), None);
        }
        writer.write_all(&[1, 2, 3]).unwrap();
        let start = Instant::now();
        let mut received = Vec::new();
        while received.len() < 3 {
            assert!(start.elapsed() < DEADLINE, "data is missing");
            let count = stream.read(&mut buffer).unwrap();
            received.extend_from_slice(&buffer[..count]);
        }
        assert_eq!(received, [1, 2, 3]);
        assert_eq!(stream.state(), StreamState::Active);
        drop(writer);
        let start = Instant::now();
        while stream.state() != StreamState::Closed {
            assert!(start.elapsed() < DEADLINE, "no end of input");
            assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        }
        assert_eq!(stream.message().as_deref(), Some("end of input"));
    }

    // A block bigger than the caller's buffer is kept for the next reads, in order.
    #[test]
    fn stdin_small_buffer_keeps_order() {
        let data: Vec<u8> = (0..=255).cycle().take(9000).collect();
        let mut stream = StdinStream::from_reader(Cursor::new(data.clone()));
        let mut received = Vec::new();
        let mut buffer = [0u8; 7];
        let start = Instant::now();
        while stream.state() != StreamState::Closed {
            assert!(start.elapsed() < DEADLINE, "no end of input");
            let count = stream.read(&mut buffer).unwrap();
            received.extend_from_slice(&buffer[..count]);
        }
        assert_eq!(received, data);
    }

    // A failed read gives `Err` and the state `Error`.
    #[test]
    fn stdin_failed_read_is_an_error() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }
        }
        let mut stream = StdinStream::from_reader(Broken);
        let mut buffer = [0u8; 4];
        let start = Instant::now();
        loop {
            match stream.read(&mut buffer) {
                Err(Error::Io(_)) => break,
                Ok(0) => assert!(start.elapsed() < DEADLINE, "no error"),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(stream.state(), StreamState::Error);
        assert!(stream.message().is_some());
    }

    // A reader that times out or is interrupted is read again, not an end.
    #[test]
    fn stdin_interrupted_read_is_retried() {
        struct Flaky(u8);
        impl Read for Flaky {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                match self.0 {
                    1 => Err(io::Error::from(io::ErrorKind::Interrupted)),
                    2 => Err(io::Error::from(io::ErrorKind::TimedOut)),
                    3 => {
                        buffer[0] = 42;
                        Ok(1)
                    }
                    _ => Ok(0),
                }
            }
        }
        let mut stream = StdinStream::from_reader(Flaky(0));
        let mut buffer = [0u8; 4];
        let start = Instant::now();
        let mut received = Vec::new();
        while stream.state() != StreamState::Closed {
            assert!(start.elapsed() < DEADLINE, "no end of input");
            let count = stream.read(&mut buffer).unwrap();
            received.extend_from_slice(&buffer[..count]);
        }
        assert_eq!(received, [42]);
    }

    // A reader that never has data (non-blocking mode) is not read in a tight loop: in
    // 200 ms a thread that waits 10 ms per call makes about 20 calls; a spinning one
    // makes thousands (limit 100, wide margin).
    #[test]
    fn stdin_reader_waits_between_empty_reads() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        struct Idle(Arc<AtomicUsize>, Arc<AtomicBool>);
        impl Read for Idle {
            fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
                self.0.fetch_add(1, Ordering::Relaxed);
                if self.1.load(Ordering::Relaxed) {
                    // Ends the thread after the test.
                    return Err(io::Error::from(io::ErrorKind::BrokenPipe));
                }
                Err(io::Error::from(io::ErrorKind::WouldBlock))
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let _stream = StdinStream::from_reader(Idle(calls.clone(), stop.clone()));
        thread::sleep(Duration::from_millis(200));
        stop.store(true, Ordering::Relaxed);
        let count = calls.load(Ordering::Relaxed);
        assert!((1..100).contains(&count), "{count} reads in 200 ms");
    }

    #[test]
    fn stdin_write_gives_zero() {
        let mut stream = StdinStream::from_reader(Cursor::new(vec![1u8]));
        assert_eq!(stream.write(&[1, 2]).unwrap(), 0);
    }

    /// A writer that records which bytes were flushed.
    #[derive(Clone, Default)]
    struct Recorder {
        written: Arc<Mutex<Vec<u8>>>,
        flushed: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for Recorder {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.written.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            let written = self.written.lock().unwrap().clone();
            *self.flushed.lock().unwrap() = written;
            Ok(())
        }
    }

    // Output: all bytes are flushed when `write` returns; read gives `Ok(0)`.
    #[test]
    fn stdout_flushes_each_block() {
        let recorder = Recorder::default();
        let mut stream = StdoutStream::from_writer(recorder.clone());
        assert_eq!(stream.state(), StreamState::Connected);
        assert_eq!(stream.write(&[1, 2, 3]).unwrap(), 3);
        assert_eq!(*recorder.flushed.lock().unwrap(), [1, 2, 3]);
        assert_eq!(stream.write(&[4]).unwrap(), 1);
        assert_eq!(*recorder.flushed.lock().unwrap(), [1, 2, 3, 4]);
        assert_eq!(stream.state(), StreamState::Active);
        let mut buffer = [0u8; 4];
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
    }
}
