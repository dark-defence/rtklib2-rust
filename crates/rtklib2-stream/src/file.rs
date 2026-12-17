//! A file as a byte stream.
//!
//! Port of C `openfile_`, `readfile`, `writefile` and `statefile` (`src/stream.c` lines
//! 591-676, 817-886, 888-960 and 786). A path of a stream has the keywords of the time
//! of its open (line 613). An output file made from a parsed path has the file options
//! of its output side: the time tag file (`::T`, `::P=`), the removal of an old tag
//! file and the swap of the file (`::S`) with its margin; that code is in the module
//! `file_write`. An input file with `::T` is a replay by its time tag file, with `::+`,
//! `::x` and `::P=`; that code is in the module `file_replay`. Known differences from
//! C: KD-S4 and KD-S9 to KD-S14 in the [module documentation of
//! `stream`](crate::stream).

use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

use rtklib2_core::time::Time;
use rtklib2_formats::keywords::{KeywordValues, replace_keywords};

use crate::Error;
use crate::file_replay::Replay;
use crate::file_write::OutputFile;
use crate::path::{Direction, FilePath};
use crate::read_result::map_read_result;
use crate::stream::{Activity, ByteStream, Failure, StreamOptions, StreamState};

/// Message at the end of a file (C `readfile` line 882 sets `end`; KD-S4).
pub(crate) const END_TEXT: &str = "end of file";

/// A file, open for reading or for writing.
///
/// At its end a read gives `Ok(0)`, the state stays `Connected` (`Active` within 200 ms
/// of data) and the message is `end of file` (C `readfile`, `src/stream.c` lines
/// 817-886). After the end no byte is read, also when the file grows (KD-S4). A replay
/// (`::T`) gives the bytes of its file at the pace of its time tag file, gives `Ok(0)`
/// while no record is due, and after the end of its time tag file reads the bytes that
/// are added to the file (KD-S14). A failed read or write gives `Err`, the state
/// `Error` and the error text as message (KD-S9). `write` gives the bytes to the
/// operating system at once: no buffer of the program holds them.
#[derive(Debug)]
pub struct FileStream {
    handle: Handle,
    direction: Direction,
    activity: Activity,
    failure: Failure,
    at_end: bool,
}

/// The open file of a stream.
#[derive(Debug)]
enum Handle {
    /// A file with no file option.
    Plain(File),
    /// An output file with path keywords and file options.
    Output(OutputFile),
    /// An input file that is replayed by its time tag file.
    Replay(Replay),
}

/// The name of a file at its open: `path` with the time keywords of `keyword_time` (C
/// `reppath`, `src/stream.c` line 613). `%r` and `%b` stay as they are (empty rover and
/// base, `src/rtkcmn.c` lines 3520-3521). C takes no time whose whole seconds are 0
/// (line 3522): then the name is the text of `path`, also with time keywords (lines
/// 3517 and 3543-3548; line 613 of `src/stream.c` does not test the result).
pub(crate) fn open_name(path: &str, keyword_time: Time) -> String {
    let mut values = KeywordValues::default();
    values.time = (keyword_time.secs() != 0).then_some(keyword_time);
    // With no time only a time keyword gives an error; C then keeps the text.
    replace_keywords(path, &values).unwrap_or_else(|_| path.to_owned())
}

/// Makes the folder of `path` when it is missing, then makes the file or empties an old
/// one (C `createdir` and `fopen` with mode `wb`, `src/stream.c` lines 616-621).
pub(crate) fn create_with_folder(path: &str) -> io::Result<File> {
    if let Some(folder) = Path::new(path).parent() {
        // The parent of a bare file name is empty: nothing to make.
        if !folder.as_os_str().is_empty() {
            std::fs::create_dir_all(folder)?;
        }
    }
    File::create(path)
}

/// The name of the time tag file of a file: its open name and `.tag` (C `openfile_`,
/// `src/stream.c` line 628).
pub(crate) fn tag_name(name: &str) -> String {
    format!("{name}.tag")
}

impl FileStream {
    /// Opens `path`. [`Direction::Input`] opens it read only. [`Direction::Output`]
    /// makes the folder of the file when it is missing (C `createdir`, lines 616-618),
    /// then makes the file or empties an old one (C `fopen` mode `wb`, line 619).
    ///
    /// Path keywords are not replaced and no `.tag` file is touched. C removes an old
    /// `<path>.tag` of every output without `::T` (lines 669-674); the open of
    /// [`open_stream`](crate::stream::open_stream) does that too.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with `path` when the folder cannot be made or the file cannot
    /// be opened (C `file open error: <path>`, lines 621-624).
    pub fn open(path: &str, direction: Direction) -> Result<FileStream, Error> {
        let open_error = |error| Error::Open {
            path: path.to_owned(),
            error,
        };
        let file = match direction {
            Direction::Input => File::open(path).map_err(open_error)?,
            Direction::Output => create_with_folder(path).map_err(open_error)?,
        };
        Ok(FileStream::new(Handle::Plain(file), direction))
    }

    /// Opens the file of a parsed path with its file options (C `openfile_`,
    /// `src/stream.c` lines 591-676). The name has the keywords of `keyword_time` (GPS
    /// time). An output gets its time tag file and removes an old one (see
    /// `OutputFile::open`), and with `::S` it swaps its file with the margin
    /// `options.swap_margin`; its tick and time come from `options.clock`.
    ///
    /// An input with `::T` is a replay: it takes its tick from `options.clock`, opens
    /// the file and its time tag file `<name>.tag`, reads the header and sets the clock
    /// to its start time (C `openfile_`, lines 602-605 and 621-654).
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with the file name when the folder or the file cannot be made or
    /// opened, and with the name of the tag file when that cannot be made or written,
    /// or, for a replay, cannot be opened or has a short or bad header (KD-S11 of
    /// [`stream`](crate::stream)).
    pub(crate) fn open_with(
        file: &FilePath,
        direction: Direction,
        options: &StreamOptions,
        keyword_time: Time,
    ) -> Result<FileStream, Error> {
        let handle = match direction {
            Direction::Input => {
                let name = open_name(&file.path, keyword_time);
                if file.time_tag {
                    Handle::Replay(Replay::open(&name, file, &options.clock)?)
                } else {
                    let input =
                        File::open(&name).map_err(|error| Error::Open { path: name, error })?;
                    Handle::Plain(input)
                }
            }
            Direction::Output => Handle::Output(OutputFile::open(
                file,
                &options.clock,
                options.swap_margin,
                keyword_time,
            )?),
        };
        Ok(FileStream::new(handle, direction))
    }

    fn new(handle: Handle, direction: Direction) -> FileStream {
        FileStream {
            handle,
            direction,
            activity: Activity::default(),
            failure: Failure::default(),
            at_end: false,
        }
    }
}

/// Which file a path names, for the file check of the stream server (KD-SV1 of
/// [`crate::server`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileId {
    /// A regular file that exists.
    Existing(FileKey),
    /// A file that does not exist yet: the nearest folder above it that exists, and
    /// the names below that folder, with `.` and `..` applied.
    New {
        folder: FileKey,
        names: Vec<OsString>,
    },
}

/// A file or folder that exists: device and inode number.
#[cfg(unix)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileKey {
    device: u64,
    inode: u64,
}

/// A file or folder that exists: its canonical path (`std::fs::canonicalize`).
#[cfg(not(unix))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileKey {
    path: PathBuf,
}

#[cfg(unix)]
fn file_key(_path: &Path, metadata: &Metadata) -> Option<FileKey> {
    use std::os::unix::fs::MetadataExt;
    Some(FileKey {
        device: metadata.dev(),
        inode: metadata.ino(),
    })
}

#[cfg(not(unix))]
fn file_key(path: &Path, _metadata: &Metadata) -> Option<FileKey> {
    std::fs::canonicalize(path)
        .ok()
        .map(|path| FileKey { path })
}

/// `Some(true)`: the path exists (a link is followed); `Some(false)`: not found;
/// `None`: another error.
fn exists(path: &Path) -> Option<bool> {
    match std::fs::metadata(path) {
        Ok(_) => Some(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// Most symbolic links with a missing target that [`file_id`] follows by their text in
/// one path; the system follows the other links. It is above the most links that Linux
/// (40, `MAXSYMLINKS` of `include/linux/namei.h`) and macOS (32, `MAXSYMLINKS` of
/// `sys/param.h`) follow in one path: the open of a path with more links fails.
const MAX_LINKS: usize = 64;

/// The file that `path` names, with no change on disk. `None` for a path that names no
/// regular file (a folder, a device, a pipe), for a path below a regular file, and for
/// a path that the system cannot look up (an error other than not found): the open
/// decides then. On systems other than Unix also `None` when the system cannot give
/// the canonical path of the file or of its folder. A symbolic link whose target does
/// not exist yet is followed by its text, as the open follows it.
pub(crate) fn file_id(path: &str) -> Option<FileId> {
    let mut path = std::path::absolute(path).ok()?;
    let mut links = 0;
    // `head` is the longest leading part that exists, `names` the rest from the first
    // part that is not found, with `.` dropped and `..` taken off the last name. With
    // no name left, `..` goes onto `head`: the system then resolves it from the real
    // folder, as the open does.
    let (head, names) = 'path: loop {
        let mut head = PathBuf::new();
        let mut names: Vec<OsString> = Vec::new();
        for (index, component) in path.components().enumerate() {
            match component {
                Component::Prefix(_) | Component::RootDir => head.push(component),
                Component::CurDir => {}
                Component::ParentDir if names.pop().is_some() => {}
                _ if !names.is_empty() => names.push(component.as_os_str().to_owned()),
                _ => {
                    let next = head.join(component);
                    if exists(&next)? {
                        head = next;
                    } else if let Ok(target) = std::fs::read_link(&next) {
                        // A link whose target does not exist yet: an earlier open can
                        // make a folder on the way to its target, so its target text
                        // takes its place, with the rest of the path.
                        links += 1;
                        if links > MAX_LINKS {
                            return None;
                        }
                        let rest: PathBuf = path.components().skip(index + 1).collect();
                        path = head.join(target).join(rest);
                        continue 'path;
                    } else {
                        names.push(component.as_os_str().to_owned());
                    }
                }
            }
        }
        break (head, names);
    };
    let metadata = std::fs::metadata(&head).ok()?;
    if names.is_empty() {
        if metadata.is_file() {
            return file_key(&head, &metadata).map(FileId::Existing);
        }
    } else if metadata.is_dir() {
        return file_key(&head, &metadata).map(|folder| FileId::New { folder, names });
    }
    None
}

/// Whether two path texts name one regular file, by the file itself (device and inode,
/// or the canonical path), also a file that does not exist yet (its folder and names).
/// `false` when a path names no regular file or the system cannot look it up: the open
/// decides then. The check of the stream server uses the same rule (KD-SV1 of
/// [`crate::server`]).
pub fn same_file(first: &str, second: &str) -> bool {
    matches!((file_id(first), file_id(second)), (Some(a), Some(b)) if a == b)
}

impl ByteStream for FileStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if self.direction != Direction::Input {
            return Ok(0);
        }
        self.failure.check()?;
        if self.at_end {
            return Ok(0);
        }
        let result = match &mut self.handle {
            Handle::Plain(file) => map_read_result(buffer.len(), file.read(buffer), END_TEXT),
            Handle::Replay(replay) => {
                // A replay never sets `at_end`: its end is not final (KD-S14).
                return match replay.read(buffer) {
                    Ok(count) => {
                        self.activity.moved(count);
                        Ok(count)
                    }
                    Err(error) => Err(self.failure.keep(Error::Io(error))),
                };
            }
            Handle::Output(_) => return Ok(0),
        };
        match result {
            Ok(count) => {
                self.activity.moved(count);
                Ok(count)
            }
            // The end of a file is no failure (C `readfile` gives 0); it is final
            // (KD-S4).
            Err(Error::Io(error)) if error.kind() == ErrorKind::UnexpectedEof => {
                self.at_end = true;
                Ok(0)
            }
            Err(error) => Err(self.failure.keep(error)),
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        if self.direction != Direction::Output {
            return Ok(0);
        }
        self.failure.check()?;
        let written = match &mut self.handle {
            Handle::Plain(file) => file
                .write_all(bytes)
                .map(|()| bytes.len())
                .map_err(Error::Io),
            // An input is checked above.
            Handle::Replay(_) => return Ok(0),
            Handle::Output(output) => output.write(bytes),
        };
        match written {
            Ok(count) => {
                self.activity.moved(count);
                Ok(count)
            }
            Err(error) => Err(self.failure.keep(error)),
        }
    }

    fn state(&self) -> StreamState {
        if self.failure.is_set() {
            StreamState::Error
        } else {
            self.activity.state(StreamState::Connected)
        }
    }

    fn message(&self) -> Option<String> {
        if let Some(text) = self.failure.text() {
            return Some(text.to_owned());
        }
        match &self.handle {
            Handle::Replay(replay) => replay.message().map(str::to_owned),
            _ => self.at_end.then(|| END_TEXT.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::stream::test_support::{Temp, assert_active_since};

    // C `reppath` (`src/rtkcmn.c` lines 3517-3548) takes no time whose whole seconds
    // are 0 and keeps the text of the path; one second later the keywords take 1970.
    #[test]
    fn open_name_keeps_the_text_at_time_zero() {
        let zero = Time::from_parts(0, 0.5).unwrap();
        assert_eq!(open_name("a_%Y.ubx", zero), "a_%Y.ubx");
        assert_eq!(open_name("a_%r.ubx", zero), "a_%r.ubx");
        let one = Time::from_parts(1, 0.0).unwrap();
        assert_eq!(open_name("a_%Y.ubx", one), "a_1970.ubx");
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

    // All bytes in order for buffers of 1, 7 and 4096 bytes; `Ok(0)` and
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

    // Active right after data, Connected after a pause over 200 ms (C
    // `TINTACT`, `src/stream.c` line 101). The sleep of 300 ms is never shorter, so
    // `Connected` is sure.
    #[test]
    fn file_state_active_then_connected() {
        let temp = Temp::new("state.bin");
        std::fs::write(&temp.0, [1u8, 2, 3]).unwrap();
        let mut stream = FileStream::open(temp.text(), Direction::Input).unwrap();
        assert_eq!(stream.state(), StreamState::Connected);
        let mut buffer = [0u8; 8];
        let before = Instant::now();
        assert_eq!(stream.read(&mut buffer).unwrap(), 3);
        assert_active_since(stream.state(), before);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.state(), StreamState::Connected);
    }

    // KD-S4: the end of a file is final. Expected values: the C read path (`fread` at
    // `src/stream.c` line 879, no `clearerr`, no new open) and the C standard rule that
    // a read with the end-of-file indicator set gives no byte (C11 7.21.7.1, 7.21.8.1).
    // Not checked by a run of C.
    #[test]
    fn file_end_is_final() {
        let temp = Temp::new("grow.bin");
        std::fs::write(&temp.0, [1u8, 2]).unwrap();
        let mut stream = FileStream::open(temp.text(), Direction::Input).unwrap();
        // C `stropen` clears the message and `openfile_` sets none.
        assert_eq!(stream.message(), None);
        let mut buffer = [0u8; 8];
        assert_eq!(stream.read(&mut buffer).unwrap(), 2);
        assert_eq!(stream.message(), None);
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        // The file grows: no byte is read, the message stays.
        let mut appender = std::fs::OpenOptions::new()
            .append(true)
            .open(&temp.0)
            .unwrap();
        appender.write_all(&[9, 8, 7]).unwrap();
        for _ in 0..2 {
            assert_eq!(stream.read(&mut buffer).unwrap(), 0);
            assert_eq!(stream.message().as_deref(), Some("end of file"));
        }
    }

    // Output: creates, truncates, and the bytes are on disk after each `write`.
    #[test]
    fn file_write_creates_truncates_and_is_unbuffered() {
        let temp = Temp::new("write.bin");
        std::fs::write(&temp.0, vec![0xEE; 100]).unwrap();
        let mut stream = FileStream::open(temp.text(), Direction::Output).unwrap();
        // Truncated at open.
        assert_eq!(std::fs::read(&temp.0).unwrap().len(), 0);
        let data = sample(1000);
        let mut written = Vec::new();
        let before = Instant::now();
        for block in data.chunks(333) {
            assert_eq!(stream.write(block).unwrap(), block.len());
            written.extend_from_slice(block);
            // The stream is still open: no buffer of the program holds bytes.
            assert_eq!(std::fs::read(&temp.0).unwrap(), written);
        }
        assert_active_since(stream.state(), before);
        assert_eq!(stream.write(&[]).unwrap(), 0);
        // A new file is made when none exists.
        let fresh = Temp::new("fresh.bin");
        let mut stream = FileStream::open(fresh.text(), Direction::Output).unwrap();
        stream.write(&[5, 6]).unwrap();
        assert_eq!(std::fs::read(&fresh.0).unwrap(), [5, 6]);
    }

    // The wrong direction gives `Ok(0)`, no change of the file or the state.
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

    // The missing folder is made.
    #[test]
    fn file_output_makes_the_folder() {
        let folder = Temp::new("folder");
        let path = folder.0.join("a").join("b").join("out.bin");
        let mut stream = FileStream::open(path.to_str().unwrap(), Direction::Output).unwrap();
        stream.write(&[1, 2, 3]).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [1, 2, 3]);
    }

    // A missing input file is an error with the path (C
    // `file open error: <path>`, `src/stream.c` line 622).
    #[test]
    fn file_missing_input_is_an_open_error() {
        let folder = Temp::new("missing");
        let path = folder.0.join("none.bin");
        let text = path.to_str().unwrap();
        match FileStream::open(text, Direction::Input) {
            Err(Error::Open { path, error }) => {
                assert_eq!(path, text);
                assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
            }
            other => panic!("unexpected {other:?}"),
        }
        // The input open made no folder.
        assert!(!folder.0.exists());
    }

    // KD-S9, Unix: a read of a folder fails (EISDIR). `Err`, `Error`, the text, and the
    // same error again.
    #[cfg(unix)]
    #[test]
    fn file_failed_read_is_kept() {
        let folder = Temp::new("folder-as-file");
        std::fs::create_dir_all(&folder.0).unwrap();
        let mut stream = FileStream::open(folder.text(), Direction::Input).unwrap();
        let mut buffer = [0u8; 8];
        let first = match stream.read(&mut buffer) {
            Err(Error::Io(error)) => error,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(stream.state(), StreamState::Error);
        assert_eq!(stream.message(), Some(first.to_string()));
        match stream.read(&mut buffer) {
            Err(Error::Io(error)) => {
                assert_eq!(error.kind(), first.kind());
                assert_eq!(error.to_string(), first.to_string());
            }
            other => panic!("unexpected {other:?}"),
        }
        // The wrong direction is checked first: `Ok(0)`, no change.
        assert_eq!(stream.write(&[1]).unwrap(), 0);
    }

    // KD-S9, Linux: `/dev/full` takes no byte (ENOSPC).
    #[cfg(target_os = "linux")]
    #[test]
    fn file_failed_write_is_kept() {
        let mut stream = FileStream::open("/dev/full", Direction::Output).unwrap();
        let first = match stream.write(&[1, 2, 3]) {
            Err(Error::Io(error)) => error,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(stream.state(), StreamState::Error);
        assert_eq!(stream.message(), Some(first.to_string()));
        match stream.write(&[4]) {
            Err(Error::Io(error)) => {
                assert_eq!(error.kind(), first.kind());
                assert_eq!(error.to_string(), first.to_string());
            }
            other => panic!("unexpected {other:?}"),
        }
        // The wrong direction is checked first.
        let mut buffer = [0u8; 4];
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
    }

    // Expected values: made-up folders, files and links, so which names open one file
    // is known by construction (no C result: the file check is a known difference).
    fn id_of(path: &Path) -> Option<FileId> {
        file_id(path.to_str().expect("path text"))
    }

    fn is_existing(id: &Option<FileId>) -> bool {
        matches!(id, Some(FileId::Existing(_)))
    }

    #[test]
    fn same_file_compares_the_file_itself() {
        let dir = Temp::new("same-file");
        std::fs::create_dir_all(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("x"), b"x").unwrap();
        std::fs::write(dir.0.join("y2"), b"y").unwrap();
        let at = |name: &str| dir.0.join(name).to_str().expect("path text").to_string();
        // An existing file by two names.
        assert!(same_file(&at("x"), &at("./x")));
        // A file that does not exist yet, by two names.
        assert!(!dir.0.join("y").exists());
        assert!(same_file(&at("sub/../y"), &at("y")));
        // Two files, a new file and an old one.
        assert!(!same_file(&at("x"), &at("y")));
        assert!(!same_file(&at("x"), &at("y2")));
        // A folder is no regular file, also with itself.
        assert!(!same_file(&at("sub"), &at("sub")));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.0.join("x"), dir.0.join("link")).unwrap();
            assert!(same_file(&at("link"), &at("x")));
        }
    }

    #[test]
    fn file_id_finds_one_existing_file_by_each_name() {
        let dir = Temp::new("id-existing");
        std::fs::create_dir_all(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        std::fs::write(dir.0.join("b"), b"b").unwrap();
        let a = id_of(&dir.0.join("a"));
        assert!(is_existing(&a));
        for name in ["./a", "sub/../a", "missing/../a"] {
            assert_eq!(id_of(&dir.0.join(name)), a, "{name}");
        }
        let b = id_of(&dir.0.join("b"));
        assert!(is_existing(&b));
        assert_ne!(a, b);
        assert!(!dir.0.join("missing").exists());
    }

    #[test]
    fn file_id_of_a_new_file_is_its_folder_and_names() {
        let dir = Temp::new("id-new");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        let new = id_of(&dir.0.join("new"));
        assert!(matches!(new, Some(FileId::New { .. })));
        assert_eq!(id_of(&dir.0.join("./new")), new);
        assert_eq!(id_of(&dir.0.join("gone/../new")), new);
        let deep = id_of(&dir.0.join("n1/new"));
        assert!(matches!(deep, Some(FileId::New { .. })));
        assert_eq!(id_of(&dir.0.join("n1/./new")), deep);
        assert_ne!(deep, new);
        assert_ne!(deep, id_of(&dir.0.join("n2/new")));
        let entries = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(entries, 1, "nothing is made");
    }

    // Unix only: links need no rights there.
    #[cfg(unix)]
    #[test]
    fn file_id_follows_links() {
        use std::os::unix::fs::symlink;
        let dir = Temp::new("id-links");
        std::fs::create_dir_all(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        symlink(dir.0.join("a"), dir.0.join("l")).unwrap();
        std::fs::hard_link(dir.0.join("a"), dir.0.join("h")).unwrap();
        symlink(dir.0.join("sub"), dir.0.join("lf")).unwrap();
        let a = id_of(&dir.0.join("a"));
        assert!(is_existing(&a));
        assert_eq!(id_of(&dir.0.join("l")), a);
        assert_eq!(id_of(&dir.0.join("h")), a);
        let new = id_of(&dir.0.join("sub/new"));
        assert!(matches!(new, Some(FileId::New { .. })));
        assert_eq!(id_of(&dir.0.join("lf/new")), new);
    }

    #[test]
    fn file_id_leaves_out_what_is_no_regular_file() {
        let dir = Temp::new("id-none");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        assert_eq!(id_of(&dir.0), None);
        assert_eq!(file_id(""), None);
        assert_eq!(id_of(&dir.0.join("a/x")), None);
        #[cfg(unix)]
        assert_eq!(file_id("/dev/null"), None);
    }

    // Unix only: links need no rights there. A link whose target does not exist yet
    // names what its target text names: the open follows it after an earlier open
    // has made a folder on the way.
    #[cfg(unix)]
    #[test]
    fn file_id_follows_a_link_whose_target_is_missing() {
        use std::os::unix::fs::symlink;
        let dir = Temp::new("id-dangling");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        symlink("m/../a", dir.0.join("up")).unwrap();
        symlink("m/..", dir.0.join("uf")).unwrap();
        symlink("new", dir.0.join("l1")).unwrap();
        symlink("l1", dir.0.join("l2")).unwrap();
        symlink(dir.0.join("m/new"), dir.0.join("deep")).unwrap();
        symlink("m/../p", dir.0.join("q")).unwrap();
        symlink("m/../q", dir.0.join("p")).unwrap();
        let a = id_of(&dir.0.join("a"));
        assert!(is_existing(&a));
        assert_eq!(id_of(&dir.0.join("up")), a);
        assert_eq!(
            id_of(&dir.0.join("uf/a")),
            a,
            "the rest of the path after a link"
        );
        let new = id_of(&dir.0.join("new"));
        assert!(matches!(new, Some(FileId::New { .. })));
        assert_eq!(id_of(&dir.0.join("l1")), new);
        assert_eq!(id_of(&dir.0.join("l2")), new);
        assert_eq!(id_of(&dir.0.join("deep")), id_of(&dir.0.join("m/new")));
        assert_eq!(id_of(&dir.0.join("p")), None, "a loop of links ends");
        let entries = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(entries, 8, "nothing is made");
    }
}
