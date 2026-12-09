//! Use of the byte stream API from another crate (epic RR-82, rule E12): the options
//! are built with `default()` and a field is set by assignment; a file is read through
//! `open_stream`.

use std::time::Duration;

use rtklib2_stream::path::{Direction, parse_stream};
use rtklib2_stream::stream::{StreamOptions, StreamState, open_stream};

#[test]
fn options_are_built_with_default_and_a_file_is_read() {
    let mut options = StreamOptions::default();
    options.timeout = Some(Duration::from_secs(3));
    assert_eq!(options.timeout, Some(Duration::from_secs(3)));
    assert_eq!(options.buffer_size, 32_768);

    let file = std::env::temp_dir().join(format!("rtklib2-stream-api-{}.bin", std::process::id()));
    let data: Vec<u8> = (0..200).collect();
    std::fs::write(&file, &data).expect("write the input file");

    let text = file.to_str().expect("path text");
    let (path, _format) = parse_stream(text, Direction::Input).expect("file text");
    let result = open_stream(&path, Direction::Input, &options);
    let mut stream = match result {
        Ok(stream) => stream,
        Err(error) => {
            let _ = std::fs::remove_file(&file);
            panic!("open failed: {error}");
        }
    };
    let mut buffer = [0u8; 256];
    let count = stream.read(&mut buffer).expect("read");
    let state = stream.state();
    let end = stream.read(&mut buffer).expect("read at the end");
    let _ = std::fs::remove_file(&file);
    assert_eq!(&buffer[..count], &data[..]);
    assert_eq!(state, StreamState::Active);
    assert_eq!(end, 0);
}
