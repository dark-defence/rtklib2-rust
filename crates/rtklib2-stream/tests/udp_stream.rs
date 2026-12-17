//! Native peers check datagram counts and exact bytes: RFC 768 User Interface and
//! Rust 1.89 `UdpSocket::send_to` / `recv_from`. Public UBX log slices are opaque
//! payloads with synthetic packet boundaries, not captured network packets.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use rtklib2_stream::Error;
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState};
use rtklib2_stream::udp::{UdpClientStream, UdpServerStream};

/// Test guard, longer than the explicit one-second output budget.
const TIMEOUT: Duration = Duration::from_secs(5);

fn options() -> StreamOptions {
    let mut options = StreamOptions::default();
    options.timeout = Some(Duration::from_secs(1));
    options
}

fn peer() -> UdpSocket {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    socket.set_read_timeout(Some(TIMEOUT)).unwrap();
    socket
}

fn server() -> UdpServerStream {
    UdpServerStream::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap()
}

fn public_bytes() -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/raw/ubx_20080526.ubx"),
    )
    .unwrap()
}

/// No packet by the guard returns None, so the caller compares with payload truth.
fn read_before(stream: &mut dyn ByteStream, capacity: usize) -> Option<Vec<u8>> {
    let deadline = Instant::now() + TIMEOUT;
    let mut buffer = vec![0; capacity];
    loop {
        let count = stream.read(&mut buffer).unwrap();
        if count > 0 {
            buffer.truncate(count);
            return Some(buffer);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn no_packet(socket: &UdpSocket) {
    socket.set_nonblocking(true).unwrap();
    assert_eq!(
        socket.recv_from(&mut [0; 1]).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    socket.set_nonblocking(false).unwrap();
}

#[test]
fn udp_client_sends_one_datagram_per_write() {
    let socket = peer();
    let mut client =
        UdpClientStream::new("127.0.0.1", socket.local_addr().unwrap().port(), &options()).unwrap();
    let data = public_bytes();
    let mut buffer = vec![0; 65_507];
    for index in 0..100 {
        let packet = &data[index..index + 31];
        assert_eq!(client.write(packet).unwrap(), packet.len());
        let (count, _) = socket.recv_from(&mut buffer).unwrap();
        assert_eq!(&buffer[..count], packet);
    }
    let packet = &data[..10_000];
    assert_eq!(client.write(packet).unwrap(), packet.len());
    let (count, _) = socket.recv_from(&mut buffer).unwrap();
    assert_eq!(count, packet.len(), "one complete datagram");
    assert_eq!(&buffer[..count], packet);
    no_packet(&socket);
}

#[test]
fn udp_server_reads_native_datagrams() {
    let mut input = server();
    let sources = [peer(), peer()];
    let data = public_bytes();
    for index in 0..100 {
        let packet = &data[index..index + 31];
        sources[index % 2]
            .send_to(packet, input.local_addr().unwrap())
            .unwrap();
        assert_eq!(read_before(&mut input, 128), Some(packet.to_vec()));
    }
}

#[test]
fn udp_read_without_datagram_is_zero_connected() {
    let mut input: Box<dyn ByteStream> = Box::new(server());
    assert_eq!(input.read(&mut [0; 128]).unwrap(), 0);
    assert_eq!(input.state(), StreamState::Connected);
    assert_eq!(input.message(), None);
}

// RFC 8085 section 5: zero-length payload valid, no UDP EOF.
#[test]
fn udp_empty_datagrams_are_not_eof() {
    let mut input = server();
    let source = peer();
    source.send_to(b"", input.local_addr().unwrap()).unwrap();
    source
        .send_to(b"after empty", input.local_addr().unwrap())
        .unwrap();
    assert_eq!(input.read(&mut [0; 128]).unwrap(), 0);
    assert_eq!(input.state(), StreamState::Connected);
    assert_eq!(input.message(), None);
    assert_eq!(read_before(&mut input, 128), Some(b"after empty".to_vec()));
    let socket = peer();
    let mut client: Box<dyn ByteStream> = Box::new(
        UdpClientStream::new("127.0.0.1", socket.local_addr().unwrap().port(), &options()).unwrap(),
    );
    assert_eq!(client.write(b"").unwrap(), 0);
    assert_eq!(socket.recv_from(&mut [0; 1]).unwrap().0, 0);
    assert_eq!(client.state(), StreamState::Connected);
    assert_eq!(client.message(), None);
    no_packet(&socket);
}

#[test]
fn udp_empty_buffer_keeps_pending_datagram() {
    let mut input = server();
    peer()
        .send_to(b"keep whole", input.local_addr().unwrap())
        .unwrap();
    assert_eq!(input.read(&mut []).unwrap(), 0);
    assert_eq!(read_before(&mut input, 128), Some(b"keep whole".to_vec()));
}

use rtklib2_stream::path::{Direction, StreamPath, parse_stream};
use rtklib2_stream::stream::open_stream;

// Factory tests use existing public path/trait API, also on a pre-UDP tree.
#[test]
fn open_stream_udp_server_reads_native_datagram() {
    let (mut input, port) = (0..16)
        .find_map(|_| {
            let reservation = peer();
            let port = reservation.local_addr().unwrap().port();
            drop(reservation);
            let path = parse_stream(&format!("udpsvr://:{port}"), Direction::Input)
                .unwrap()
                .0;
            match open_stream(&path, Direction::Input, &options()) {
                Ok(stream) => Some((stream, port)),
                Err(Error::Open { error, .. }) if error.kind() == ErrorKind::AddrInUse => None,
                Err(error) => panic!("UDP input factory: {error:?}"),
            }
        })
        .expect("free reserved UDP port");
    peer()
        .send_to(b"factory input", (Ipv4Addr::LOCALHOST, port))
        .unwrap();
    assert_eq!(
        read_before(input.as_mut(), 128),
        Some(b"factory input".to_vec())
    );
}

#[test]
fn open_stream_udp_client_sends_native_datagram() {
    let socket = peer();
    let port = socket.local_addr().unwrap().port();
    let path = parse_stream(&format!("udpcli://127.0.0.1:{port}"), Direction::Output)
        .unwrap()
        .0;
    let mut output = open_stream(&path, Direction::Output, &options()).expect("UDP output factory");
    assert_eq!(output.write(b"factory output").unwrap(), 14);
    let mut buffer = [0; 128];
    let count = socket.recv_from(&mut buffer).unwrap().0;
    assert_eq!(&buffer[..count], b"factory output");
}

#[test]
fn udp_unused_directions_and_factory_guards() {
    let mut input = server();
    let source = peer();
    source
        .send_to(b"queued", input.local_addr().unwrap())
        .unwrap();
    assert_eq!(input.write(b"unused").unwrap(), 0);
    assert_eq!(read_before(&mut input, 128), Some(b"queued".to_vec()));
    let mut output =
        UdpClientStream::new("127.0.0.1", source.local_addr().unwrap().port(), &options()).unwrap();
    assert_eq!(output.read(&mut [0; 1]).unwrap(), 0);
    no_packet(&source);
    assert!(output.write(&vec![0; 65_508]).is_err());
    assert_eq!(output.read(&mut [0; 1]).unwrap(), 0);
    for (path, direction, expected) in [
        (
            StreamPath::UdpServer { port: 0 },
            Direction::Output,
            "udpsvr",
        ),
        (
            StreamPath::UdpClient {
                host: "::1".to_owned(),
                port: 9,
            },
            Direction::Input,
            "udpcli",
        ),
    ] {
        assert!(matches!(open_stream(&path, direction, &options()),
            Err(Error::DirectionNotAllowed { scheme, direction: actual })
                if scheme == expected && direction == actual));
    }
}

