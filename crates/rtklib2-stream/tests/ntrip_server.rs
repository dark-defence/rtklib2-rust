//! Public SOURCE upload checks. Request oracle: stored C captures in
//! `testdata/reference/commands.txt`, section "NTRIP source requests". Only agent text
//! differs (KD-NC2 of `rtklib2_stream::ntrip`). Other cases use synthetic peer events;
//! opaque payload comes from the public upstream UBX fixture. No outside network.

use std::net::TcpListener;
use std::time::Duration;

use rtklib2_stream::Error;
use rtklib2_stream::command::{Command, parse_command_file};
use rtklib2_stream::ntrip::NtripServerStream;
use rtklib2_stream::path::{Direction, StreamPath, parse_stream};
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState, open_stream};

#[allow(dead_code, reason = "source peer serves between stream calls")]
mod loopback;
use loopback::{source_peer, with_port_agent};

fn options(proxy: Option<String>) -> StreamOptions {
    let mut options = StreamOptions::default();
    options.timeout = Some(Duration::from_secs(1));
    options.reconnect = Duration::from_millis(50);
    options.proxy = proxy;
    options
}

fn source(text: &str, proxy: Option<String>) -> Box<dyn ByteStream> {
    let (path, _) = parse_stream(text, Direction::Output).unwrap();
    open_stream(&path, Direction::Output, &options(proxy)).unwrap()
}


#[test]
fn ntrips_external_construction_and_factory() {
    fn send<T: Send>(_: &T) {}
    let (path, _) = parse_stream(
        "ntrips://user:pw@127.0.0.1:1234/MOUNT:RTCM3",
        Direction::Output,
    )
    .unwrap();
    let StreamPath::NtripServer(caster) = &path else {
        panic!("source path")
    };
    let mut options = StreamOptions::default();
    options.timeout = Some(Duration::from_secs(1));
    let stream = NtripServerStream::new(caster, &options).unwrap();
    send(&stream);
    let stream: Box<dyn ByteStream> = Box::new(stream);
    assert_eq!(stream.state(), StreamState::Waiting);
    assert!(stream.message().is_none());
    assert!(open_stream(&path, Direction::Output, &options).is_ok());
    assert!(matches!(
        open_stream(&path, Direction::Input, &options),
        Err(Error::DirectionNotAllowed {
            scheme: "ntrips",
            direction: Direction::Input
        })
    ));
}

#[test]
fn ntrips_request_equals_c() {
    for (text, proxy, stored) in [
        (
            "ntrips://user:pw@127.0.0.1:{port}/MOUNT:RTCM3",
            false,
            include_bytes!("../../../testdata/reference/str2str_ntrips_request_a.txt").as_slice(),
        ),
        (
            "ntrips://caster.invalid/MOUNT",
            true,
            include_bytes!("../../../testdata/reference/str2str_ntrips_request_b.txt").as_slice(),
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut source = source(
            &text.replace("{port}", &port.to_string()),
            proxy.then(|| format!("127.0.0.1:{port}")),
        );
        // Missing request remains an empty capture; first verdict compares C bytes.
        let actual = source_peer(source.as_mut(), &listener)
            .map(|(_, bytes)| bytes)
            .unwrap_or_default();
        assert_eq!(actual, with_port_agent(stored), "stored C SOURCE request");
    }
}

#[test]
fn ntrips_peer_fixture_sections() {
    let text = include_str!("../../../testdata/stream/ntrips_peer.cmd");
    assert_eq!(text, "# Loopback SOURCE peer\n@\n@\nOK #100\n");
    let commands = parse_command_file(text).unwrap();
    assert!(commands.start.is_empty() && commands.stop.is_empty());
    assert_eq!(
        commands.periodic,
        [(Command::Text("OK".into()), Duration::from_millis(100))]
    );
}
