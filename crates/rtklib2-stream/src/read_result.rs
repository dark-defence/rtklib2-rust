// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! The one mapping of a std read result to the read contract of this crate.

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
        other => map_datagram_result(other),
    }
}

/// No-data errors shared by reads and unsent UDP datagrams.
pub(crate) fn is_transient(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::TimedOut | ErrorKind::Interrupted | ErrorKind::WouldBlock
    )
}

/// Maps one datagram receive; an empty datagram is data of length zero, never EOF
/// (RFC 8085 section 5; std `UdpSocket::recv_from`).
pub(crate) fn map_datagram_result(result: std::io::Result<usize>) -> Result<usize, Error> {
    match result {
        Ok(count) => Ok(count),
        Err(error) if is_transient(error.kind()) => Ok(0),
        Err(error) => Err(Error::Io(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // An empty datagram gives 0 bytes: known difference KD-UDP4 of the module
    // documentation of `crate::udp`, the rule of rtklib2.
    #[test]
    fn udp_datagram_result_keeps_zero() {
        assert_eq!(map_datagram_result(Ok(0)).unwrap(), 0);
        assert_eq!(map_datagram_result(Ok(7)).unwrap(), 7);
        for kind in [
            ErrorKind::WouldBlock,
            ErrorKind::Interrupted,
            ErrorKind::TimedOut,
        ] {
            assert_eq!(map_datagram_result(Err(kind.into())).unwrap(), 0);
        }
        let Err(Error::Io(error)) = map_datagram_result(Err(ErrorKind::BrokenPipe.into())) else {
            panic!("expected I/O error");
        };
        assert_eq!(error.kind(), ErrorKind::BrokenPipe);
    }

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
