//! A plain file as a byte stream.
//!
//! Port of the plain-file part of C `openfile_`, `readfile`, `writefile` and
//! `statefile` (`src/stream.c` lines 591-676, 817-886, 786). The file options (time
//! tag file, start, speed, swap) come with RR-90. Known differences from C: KD-S4 in
//! the [module documentation of `stream`](crate::stream).

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use crate::Error;
use crate::path::Direction;
use crate::read_result::map_read_result;
use crate::stream::{Activity, ByteStream, StreamState};

/// Message at the end of a file (C `readfile` line 882 sets `end`; KD-S4).
const END_TEXT: &str = "end of file";

/// A plain file, open for reading or for writing.
///
/// At its end a read gives `Ok(0)`, the state stays `Connected` and the message is
/// `end of file` until new bytes come (C `readfile`, `src/stream.c` lines 817-886).
/// `write` gives the bytes to the operating system at once: no buffer of the program
/// holds them.
#[derive(Debug)]
pub struct FileStream {
    file: File,
    direction: Direction,
    activity: Activity,
    at_end: bool,
}

impl FileStream {
    /// Opens `path`. [`Direction::Input`] opens it read only. [`Direction::Output`]
    /// makes the folder of the file when it is missing (C `createdir`, lines 616-618),
    /// then makes the file or empties an old one (C `fopen` mode `wb`, line 619).
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the file cannot be opened (C `file open error`, lines
    /// 621-624) or the folder cannot be made.
    pub fn open(path: &str, direction: Direction) -> Result<FileStream, Error> {
        let file = match direction {
            Direction::Input => File::open(path)?,
            Direction::Output => {
                if let Some(folder) = Path::new(path).parent() {
                    // The parent of a bare file name is empty: nothing to make.
                    if !folder.as_os_str().is_empty() {
                        std::fs::create_dir_all(folder)?;
                    }
                }
                File::create(path)?
            }
        };
        Ok(FileStream {
            file,
            direction,
            activity: Activity::default(),
            at_end: false,
        })
    }
}

impl ByteStream for FileStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if self.direction != Direction::Input {
            return Ok(0);
        }
        match map_read_result(buffer.len(), self.file.read(buffer), END_TEXT) {
            Ok(count) => {
                if count > 0 {
                    self.at_end = false;
                }
                self.activity.moved(count);
                Ok(count)
            }
            // The end of a file is no failure: the file may grow.
            Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                self.at_end = true;
                Ok(0)
            }
            Err(error) => Err(error),
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        if self.direction != Direction::Output {
            return Ok(0);
        }
        self.file.write_all(bytes)?;
        self.activity.moved(bytes.len());
        Ok(bytes.len())
    }

    fn state(&self) -> StreamState {
        self.activity.state(StreamState::Connected)
    }

    fn message(&self) -> Option<String> {
        self.at_end.then(|| END_TEXT.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;

    /// A unique path in the temp folder; removed on drop (file or folder).
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Temp {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            Temp(std::env::temp_dir().join(format!(
                "rtklib2-stream-{}-{unique}-{name}",
                std::process::id()
            )))
        }

        fn text(&self) -> &str {
            self.0.to_str().expect("path text")
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// Made-up bytes with no repeat of a short period.
    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    fn read_all(stream: &mut FileStream, chunk: usize) -> Vec<u8> {
        let mut received = Vec::new();
        let mut buffer = vec![0u8; chunk];
        loop {
            let count = stream.read(&mut buffer).unwrap();
            if count == 0 {
                return received;
            }
            received.extend_from_slice(&buffer[..count]);
        }
    }

    // Rule 1: all bytes in order for buffers of 1, 7 and 4096 bytes; `Ok(0)` and
    // `Connected` at the end.
    #[test]
    fn file_read_in_order() {
        let data = sample(10_000);
        let temp = Temp::new("read.bin");
        std::fs::write(&temp.0, &data).unwrap();
        for chunk in [1, 7, 4096] {
            let mut stream = FileStream::open(temp.text(), Direction::Input).unwrap();
            assert_eq!(read_all(&mut stream, chunk), data, "chunk {chunk}");
            let mut buffer = vec![0u8; chunk];
            assert_eq!(stream.read(&mut buffer).unwrap(), 0);
            assert_eq!(stream.message().as_deref(), Some("end of file"));
            // Still open at the end (C `statefile` line 788); `Active` right after data
            // (C `strstat` line 3035).
            assert!(matches!(
                stream.state(),
                StreamState::Connected | StreamState::Active
            ));
        }
    }

    // Rule 4: Active right after data, Connected after a pause over 200 ms (C
    // `TINTACT`, `src/stream.c` line 101).
    #[test]
    fn file_state_active_then_connected() {
        let temp = Temp::new("state.bin");
        std::fs::write(&temp.0, [1u8, 2, 3]).unwrap();
        let mut stream = FileStream::open(temp.text(), Direction::Input).unwrap();
        assert_eq!(stream.state(), StreamState::Connected);
        let mut buffer = [0u8; 8];
        assert_eq!(stream.read(&mut buffer).unwrap(), 3);
        assert_eq!(stream.state(), StreamState::Active);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.state(), StreamState::Connected);
    }

    // Rule 7: the message at the end, and `None` after new bytes are read.
    #[test]
    fn file_end_message_and_growth() {
        let temp = Temp::new("grow.bin");
        std::fs::write(&temp.0, [1u8, 2]).unwrap();
        let mut stream = FileStream::open(temp.text(), Direction::Input).unwrap();
        assert_eq!(stream.message(), None);
        let mut buffer = [0u8; 8];
        assert_eq!(stream.read(&mut buffer).unwrap(), 2);
        assert_eq!(stream.message(), None);
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        // The file grows.
        let mut appender = std::fs::OpenOptions::new()
            .append(true)
            .open(&temp.0)
            .unwrap();
        appender.write_all(&[9, 8, 7]).unwrap();
        assert_eq!(stream.read(&mut buffer).unwrap(), 3);
        assert_eq!(&buffer[..3], &[9, 8, 7]);
        assert_eq!(stream.message(), None);
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
    }

    // Rule 2: creates, truncates, and the bytes are on disk after each `write`.
    #[test]
    fn file_write_creates_truncates_and_is_unbuffered() {
        let temp = Temp::new("write.bin");
        std::fs::write(&temp.0, vec![0xEE; 100]).unwrap();
        let mut stream = FileStream::open(temp.text(), Direction::Output).unwrap();
        // Truncated at open.
        assert_eq!(std::fs::read(&temp.0).unwrap().len(), 0);
        let data = sample(1000);
        let mut written = Vec::new();
        for block in data.chunks(333) {
            assert_eq!(stream.write(block).unwrap(), block.len());
            written.extend_from_slice(block);
            // The stream is still open: no buffer of the program holds bytes.
            assert_eq!(std::fs::read(&temp.0).unwrap(), written);
        }
        assert_eq!(stream.state(), StreamState::Active);
        assert_eq!(stream.write(&[]).unwrap(), 0);
        // A new file is made when none exists.
        let fresh = Temp::new("fresh.bin");
        let mut stream = FileStream::open(fresh.text(), Direction::Output).unwrap();
        stream.write(&[5, 6]).unwrap();
        assert_eq!(std::fs::read(&fresh.0).unwrap(), [5, 6]);
    }

    // Rule 10: wrong direction gives `Ok(0)`, no change of the file or the state.
    #[test]
    fn file_direction() {
        let temp = Temp::new("direction.bin");
        std::fs::write(&temp.0, [1u8, 2, 3]).unwrap();
        let mut input = FileStream::open(temp.text(), Direction::Input).unwrap();
        assert_eq!(input.write(&[9, 9]).unwrap(), 0);
        assert_eq!(input.state(), StreamState::Connected);
        assert_eq!(std::fs::read(&temp.0).unwrap(), [1, 2, 3]);
        let mut buffer = [0u8; 8];
        assert_eq!(input.read(&mut buffer).unwrap(), 3);
        drop(input);
        let mut output = FileStream::open(temp.text(), Direction::Output).unwrap();
        // The output open emptied the file; put bytes in and try to read them.
        output.write(&[4, 5, 6]).unwrap();
        assert_eq!(output.read(&mut buffer).unwrap(), 0);
        assert_eq!(std::fs::read(&temp.0).unwrap(), [4, 5, 6]);
    }

    // Rule 11: the missing folder is made.
    #[test]
    fn file_output_makes_the_folder() {
        let folder = Temp::new("folder");
        let path = folder.0.join("a").join("b").join("out.bin");
        let mut stream = FileStream::open(path.to_str().unwrap(), Direction::Output).unwrap();
        stream.write(&[1, 2, 3]).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [1, 2, 3]);
    }

    // Rule 12: a missing input file is an error (C `file open error`).
    #[test]
    fn file_missing_input_is_an_error() {
        let folder = Temp::new("missing");
        let path = folder.0.join("none.bin");
        match FileStream::open(path.to_str().unwrap(), Direction::Input) {
            Err(Error::Io(error)) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound),
            other => panic!("unexpected {other:?}"),
        }
        // The input open made no folder.
        assert!(!folder.0.exists());
    }
}
