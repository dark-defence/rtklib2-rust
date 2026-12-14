//! Use of the byte stream API from another crate: the options are built with
//! `default()` and a field is set by assignment; a file is read through `open_stream`.

use std::time::{Duration, Instant};

use rtklib2_stream::path::{Direction, parse_stream};
use rtklib2_stream::stream::{StreamOptions, StreamState, open_stream};

/// A stream is active this long after data moved (`TINTACT`, `src/stream.c` line 101).
const ACTIVE_WINDOW: Duration = Duration::from_millis(200);

/// Removes the file on drop, also when the test fails.
struct RemoveOnDrop(std::path::PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn options_are_built_with_default_and_a_file_is_read() {
    let mut options = StreamOptions::default();
    options.timeout = Some(Duration::from_secs(3));
    assert_eq!(options.timeout, Some(Duration::from_secs(3)));
    assert_eq!(options.buffer_size, 32_768);

    let file = RemoveOnDrop(
        std::env::temp_dir().join(format!("rtklib2-stream-api-{}.bin", std::process::id())),
    );
    let data: Vec<u8> = (0..200).collect();
    std::fs::write(&file.0, &data).expect("write the input file");

    let text = file.0.to_str().expect("path text");
    let (path, _format) = parse_stream(text, Direction::Input).expect("file text");
    let mut stream = open_stream(&path, Direction::Input, &options).expect("open");
    let mut buffer = [0u8; 256];
    let before = Instant::now();
    let count = stream.read(&mut buffer).expect("read");
    assert_eq!(&buffer[..count], &data[..]);
    // Active up to 200 ms after the data (C `strstat`, `src/stream.c` line 3035); a
    // runner that stalled longer may see `Connected`.
    let state = stream.state();
    let took = before.elapsed();
    if took <= ACTIVE_WINDOW {
        assert_eq!(state, StreamState::Active, "after {took:?}");
    } else {
        assert!(
            matches!(state, StreamState::Active | StreamState::Connected),
            "{state:?} after {took:?}"
        );
    }
    assert_eq!(stream.read(&mut buffer).expect("read at the end"), 0);
}
