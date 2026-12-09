//! The one mapping of a std read result to the read contract of this crate
//! (epic RR-82, rule E13).

use std::io::ErrorKind;

use crate::Error;

/// Maps a std read result to the read contract.
///
/// - `Ok(n)` with `n > 0`: data.
/// - `Ok(0)` for an empty buffer: no data in this call.
/// - `Ok(0)` for a non-empty buffer: end of file, `Err` of kind
///   `ErrorKind::UnexpectedEof` with the text `eof_text`.
/// - `TimedOut`, `Interrupted` and `WouldBlock`: no data, `Ok(0)`. A read timeout of a
///   std `TcpStream` gives `WouldBlock` on Unix and `TimedOut` on Windows (std
///   documentation of `TcpStream::set_read_timeout`).
/// - Any other error: `Err(Error::Io)`.
///
/// Source for the serial port (serial2 0.2.39): on unix `read` returns the result of
/// `read(2)` after `poll`, and a timeout is `ErrorKind::TimedOut`
/// (`src/sys/unix/mod.rs` lines 246-263), so `Ok(0)` for a non-empty buffer is end of
/// file; on Windows a `BrokenPipe` of a read is mapped to `Ok(0)`
/// (`src/sys/windows/mod.rs` lines 235-236 and 385-391). `poll` does not retry EINTR,
/// so `Interrupted` may come.
pub(crate) fn map_read_result(
    buffer_len: usize,
    result: std::io::Result<usize>,
    eof_text: &str,
) -> Result<usize, Error> {
    match result {
        Ok(0) if buffer_len > 0 => Err(Error::Io(std::io::Error::new(
            ErrorKind::UnexpectedEof,
            eof_text.to_owned(),
        ))),
        Ok(count) => Ok(count),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::TimedOut | ErrorKind::Interrupted | ErrorKind::WouldBlock
            ) =>
        {
            Ok(0)
        }
        Err(error) => Err(Error::Io(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-made results; source of the cases: serial2 0.2.39
    // `src/sys/unix/mod.rs` 246-263 and `src/sys/windows/mod.rs` 235-236; std
    // `TcpStream::set_read_timeout` for `WouldBlock`.
    #[test]
    fn map_read_result_cases() {
        use std::io::Error as IoError;
        const TEXT: &str = "end of file test";
        // Data.
        assert!(matches!(map_read_result(8, Ok(5), TEXT), Ok(5)));
        // End of file with a non-empty buffer.
        match map_read_result(8, Ok(0), TEXT) {
            Err(Error::Io(error)) => {
                assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
                assert_eq!(error.to_string(), TEXT);
            }
            other => panic!("unexpected {other:?}"),
        }
        // Empty buffer.
        assert!(matches!(map_read_result(0, Ok(0), TEXT), Ok(0)));
        // Timeout, interruption and would-block.
        for kind in [
            ErrorKind::TimedOut,
            ErrorKind::Interrupted,
            ErrorKind::WouldBlock,
        ] {
            let result = Err(IoError::from(kind));
            assert!(
                matches!(map_read_result(8, result, TEXT), Ok(0)),
                "{kind:?}"
            );
        }
        // Any other error.
        let other = Err(IoError::from(ErrorKind::BrokenPipe));
        match map_read_result(8, other, TEXT) {
            Err(Error::Io(error)) => assert_eq!(error.kind(), ErrorKind::BrokenPipe),
            other => panic!("unexpected {other:?}"),
        }
    }
}
