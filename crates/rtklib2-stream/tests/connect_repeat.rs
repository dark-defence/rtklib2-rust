//! Tests of the helper of the loopback tests that repeats a connect. The errors are
//! made here from the system error number, so the tests run on every system.

use std::io::Error;
use std::time::{Duration, Instant};

#[allow(dead_code, reason = "this file uses only the repeat of a connect")]
mod loopback;

use loopback::{NO_BUFFER_SPACE, repeat_connect, repeat_within};

fn no_buffer_space() -> Error {
    Error::from_raw_os_error(NO_BUFFER_SPACE)
}

#[test]
fn connect_is_repeated_until_it_works() {
    let mut calls = 0;
    let result = repeat_connect(|| {
        calls += 1;
        if calls <= 2 {
            Err(no_buffer_space())
        } else {
            Ok(calls)
        }
    });
    assert_eq!(result.unwrap(), 3);
}

#[test]
fn connect_with_a_library_error_is_repeated_too() {
    let mut calls = 0;
    let result = repeat_connect(|| {
        calls += 1;
        if calls == 1 {
            Err(rtklib2_stream::Error::Io(no_buffer_space()))
        } else {
            Ok(calls)
        }
    });
    assert_eq!(result.unwrap(), 2);
}

#[test]
fn another_error_goes_to_the_caller_at_once() {
    let mut calls = 0;
    let result: Result<(), Error> = repeat_connect(|| {
        calls += 1;
        // The number next to the repeated one.
        Err(Error::from_raw_os_error(NO_BUFFER_SPACE + 1))
    });
    assert_eq!(result.unwrap_err().raw_os_error(), Some(10056));
    assert_eq!(calls, 1);
}

#[test]
fn the_error_goes_to_the_caller_at_the_end_of_the_time() {
    let limit = Duration::from_millis(120);
    let start = Instant::now();
    let mut calls = 0;
    let result: Result<(), Error> = repeat_within(limit, || {
        calls += 1;
        Err(no_buffer_space())
    });
    assert!(start.elapsed() >= limit);
    assert_eq!(result.unwrap_err().raw_os_error(), Some(10055));
    assert!(calls > 1, "{calls}");
}
