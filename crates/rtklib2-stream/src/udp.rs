//! IPv4 UDP streams. Input takes one datagram from any sender per read.
//!
//! Use a buffer large enough for each packet. A short buffer keeps native
//! `recv_from` behavior: Linux/macOS return its prefix and discard its tail;
//! Windows reports an oversized-message error and discards its tail. No tail is
//! saved. UDP has no EOF: no packet and an empty packet both give `Ok(0)`.
//!
//! # Known differences from C
//!
//! - KD-UDP1: system socket buffers keep their defaults. C requests both sizes from
//!   its stream buffer (`genudp`, `src/stream.c` lines 2154-2157); std has no setter.
//! - KD-UDP2: no `SO_REUSEADDR`. The recorded C build enables it (`src/stream.c`
//!   lines 2165-2167); std UDP bind has no portable setter. One listener owns its
//!   address; another program's socket options are outside this rule.
//! - KD-UDP4: empty packet read gives 0, and an empty read buffer consumes nothing.
//!   C maps zero receive to -1 (`src/stream.c` lines 2231-2232). Nontransient I/O
//!   errors are typed and sticky with Error state; C returns native failure and
//!   keeps state 2 (lines 2144 and 2235-2237). Error text comes from std.

use std::net::{SocketAddr, SocketAddrV4, UdpSocket};

use crate::Error;
use crate::read_result::map_datagram_result;
use crate::stream::{Activity, ByteStream, Failure, StreamState};

/// Shared UDP activity and first failure.
#[derive(Debug, Default)]
struct Status {
    activity: Activity,
    failure: Failure,
}

impl Status {
    fn complete(&mut self, result: Result<usize, Error>) -> Result<usize, Error> {
        match result {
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
        self.failure.text().map(str::to_owned)
    }
}

/// A nonblocking IPv4 datagram input. `write` always gives `Ok(0)`.
///
/// Port of `openudpsvr` and `readudpsvr` (`src/stream.c` lines 2194 and 2219).
/// Drop closes the socket. Known differences: KD-UDP1, KD-UDP2 and KD-UDP4 in
/// [module documentation](self).
#[derive(Debug)]
pub struct UdpServerStream {
    socket: UdpSocket,
    status: Status,
}

impl UdpServerStream {
    /// Binds `address` now. Port 0 asks the system for a free port.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] when bind or nonblocking setup fails.
    ///
    /// ```
    /// use std::net::{Ipv4Addr, SocketAddrV4};
    /// use rtklib2_stream::udp::UdpServerStream;
    /// # fn main() -> Result<(), rtklib2_stream::Error> {
    /// let input = UdpServerStream::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
    /// assert_ne!(input.local_addr()?.port(), 0);
    /// # Ok(())
    /// # }
    /// ```
    pub fn bind(address: SocketAddrV4) -> Result<Self, Error> {
        let open = |error| Error::Open {
            path: address.to_string(),
            error,
        };
        let socket = UdpSocket::bind(address).map_err(open)?;
        socket.set_nonblocking(true).map_err(open)?;
        Ok(Self {
            socket,
            status: Status::default(),
        })
    }

    /// Bound address, including the port chosen for port 0.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the system cannot read the address.
    pub fn local_addr(&self) -> Result<SocketAddr, Error> {
        Ok(self.socket.local_addr()?)
    }
}

impl ByteStream for UdpServerStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.status.failure.check()?;
        if buffer.is_empty() {
            return Ok(0);
        }
        let result = map_datagram_result(self.socket.recv_from(buffer).map(|(count, _)| count));
        self.status.complete(result)
    }

    fn write(&mut self, _bytes: &[u8]) -> Result<usize, Error> {
        Ok(0)
    }

    fn state(&self) -> StreamState {
        self.status.state()
    }

    fn message(&self) -> Option<String> {
        self.status.message()
    }
}
