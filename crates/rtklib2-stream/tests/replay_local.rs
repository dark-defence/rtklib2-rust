//! Replay of a pair that the C program `str2str` recorded from a receiver with `::T`:
//! the data file `stream/rec.ubx` and its time tag file `stream/rec.ubx.tag` in the
//! local test data folder that the variable `RTKLIB2_LOCAL_TESTDATA` names (receiver
//! logs stay local, not in Git). The folder `stream/c/` there holds the one output file
//! of the C replay `str2str -in file://<folder>/stream/rec.ubx::T::x1000 -out
//! file://<folder>/stream/c/o_%Y%m%d%h%M%S.ubx`. The test checks the layout of the time
//! tag file of the C writer and that the replay of this crate gives the output of C:
//! the same file name and the same bytes. It reads no value of the recording into its
//! text: the expected name is the name of the C output file.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rtklib2_formats::timetag::{ENCODED_HEADER_LEN, PositionSize, decode_header, decode_record};
use rtklib2_stream::path::{Direction, parse_stream};
use rtklib2_stream::server::{ServerConfig, StreamServer, StreamSpec};

/// The variable that names the local test data folder.
const LOCAL_TESTDATA: &str = "RTKLIB2_LOCAL_TESTDATA";
/// The longest wait for the end of the replay.
const TIMEOUT: Duration = Duration::from_secs(120);
/// The pause between two looks at the status of the server.
const POLL: Duration = Duration::from_millis(20);
/// The message of a file input at the end of its file.
const END_OF_FILE: &str = "end of file";

/// A folder under the temporary folder, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!(
            "rtklib2-replay-local-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("make the test folder");
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The local test data folder from the variable. Panics when the variable is missing or
/// names no folder.
fn local_testdata_dir() -> PathBuf {
    let folder = std::env::var_os(LOCAL_TESTDATA)
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("set {LOCAL_TESTDATA} to the local test data folder"));
    assert!(folder.is_dir(), "{LOCAL_TESTDATA} names no folder");
    folder
}

/// The names of the files in `folder`, sorted, without the names that start with `.`
/// (files of the system, for example `.DS_Store`).
fn file_names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("read the folder")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();
    names
}

/// A stream of the server from its path text.
fn spec(text: &str, direction: Direction) -> StreamSpec {
    let (path, _format) = parse_stream(text, direction).expect("stream path");
    StreamSpec::new(path)
}

// C writes a header of 76 bytes (`src/stream.c` lines 656-662) and then records of a
// tick of 4 bytes and a position of 4 bytes (`::P=4`, lines 932-942). The write of 0
// bytes at the start of the C server (`src/streamsvr.c` lines 703-708) gives the first
// record, at the position 0; positions never fall, and the last one is at most the size
// of the data file. A replay names its outputs by the start time of the header
// (`src/stream.c` lines 653 and 733) and gives all bytes of the data file after the end
// of its time tag file (lines 852-861).
#[test]
#[ignore = "local data"]
fn local_replay_of_a_recorded_pair() {
    let folder = local_testdata_dir().join("stream");
    let data_path = folder.join("rec.ubx");
    let data = std::fs::read(&data_path).expect("read stream/rec.ubx");
    let tag = std::fs::read(folder.join("rec.ubx.tag")).expect("read stream/rec.ubx.tag");
    decode_header(&tag).expect("header of stream/rec.ubx.tag");
    let size = PositionSize::Four;
    let records = tag.get(ENCODED_HEADER_LEN..).expect("whole header");
    assert!(records.len() % size.record_len() == 0, "whole records");
    let positions: Vec<u64> = records
        .chunks(size.record_len())
        .map(|bytes| decode_record(bytes, size).expect("record").position)
        .collect();
    assert!(
        positions.first() == Some(&0),
        "first record: the write of 0 bytes"
    );
    assert!(
        positions.windows(2).all(|pair| pair[0] <= pair[1]),
        "positions fall"
    );
    let length = data.len() as u64;
    assert!(
        positions.last().is_some_and(|last| *last <= length),
        "last position"
    );

    let out = TempDir::new("replay");
    let input = format!("file://{}::T::x1000", data_path.display());
    let output = format!("file://{}", out.0.join("o_%Y%m%d%h%M%S.ubx").display());
    let config = ServerConfig::new(
        spec(&input, Direction::Input),
        vec![spec(&output, Direction::Output)],
    );
    let server = StreamServer::start(config).expect("start the replay");
    let start = Instant::now();
    loop {
        let status = server.status();
        let ended = status.streams[0].message.as_deref() == Some(END_OF_FILE);
        if ended && status.streams[1].bytes_written == length {
            break;
        }
        assert!(start.elapsed() < TIMEOUT, "the replay did not end");
        std::thread::sleep(POLL);
    }
    let _status = server.stop();

    let c_folder = folder.join("c");
    let c_names = file_names(&c_folder);
    assert!(
        c_names.len() == 1,
        "one output file of the C replay in stream/c"
    );
    assert!(
        file_names(&out.0) == c_names,
        "name of the output is not the C name"
    );
    let ours = std::fs::read(out.0.join(&c_names[0])).expect("read the output");
    assert!(ours == data, "the output differs from stream/rec.ubx");
    let theirs = std::fs::read(c_folder.join(&c_names[0])).expect("read the C output");
    assert!(ours == theirs, "the output differs from the C output");
}
