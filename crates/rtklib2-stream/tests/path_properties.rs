//! Round trips of documented stream grammar through a test-only canonical printer.
//! Reversible ASCII, decimal ports, exact binary file options, no credentials.
//! Every variant, legal direction and format name checked; no stream opened.

#[path = "../../rtklib2-formats/tests/properties/runner.rs"]
mod runner;

use proptest::prelude::*;
use rtklib2_stream::Error;
use rtklib2_stream::path::{Direction, StreamFormat, StreamPath, parse_stream};
use rtklib2_stream::serial::{FlowControl, Parity};
use std::net::Ipv4Addr;
use std::time::Duration;

const FORMATS: [(&str, StreamFormat); 13] = [
    ("rtcm2", StreamFormat::Rtcm2),
    ("rtcm3", StreamFormat::Rtcm3),
    ("nov", StreamFormat::Novatel),
    ("ubx", StreamFormat::Ubx),
    ("swift", StreamFormat::Swift),
    ("hemis", StreamFormat::Hemisphere),
    ("stq", StreamFormat::Skytraq),
    ("javad", StreamFormat::Javad),
    ("nvs", StreamFormat::Nvs),
    ("binex", StreamFormat::Binex),
    ("rt17", StreamFormat::Rt17),
    ("sbf", StreamFormat::Sbf),
    ("unicore", StreamFormat::Unicore),
];

struct Model {
    name: String,
    port: u16,
    start: f64,
    speed: f64,
    swap: f64,
    tag: bool,
    wide: bool,
    explicit_port: bool,
}

fn model_text(kind: u8, m: &Model) -> String {
    let port = if m.explicit_port {
        format!(":{}", m.port)
    } else {
        String::new()
    };
    match kind {
        0 => format!("serial://{}:38400:8:N:1:rts", m.name),
        1 => format!("tcpsvr://:{}", m.port),
        2 => format!("tcpcli://{}.invalid:{}", m.name, m.port),
        3 | 4 => format!(
            "{}://{}.invalid{port}/{}:STR",
            if kind == 3 { "ntrip" } else { "ntrips" },
            m.name,
            m.name
        ),
        5 => format!("ntripc://127.0.0.1{port}/{}:STR", m.name),
        6 => format!("udpsvr://127.0.0.1:{}", m.port),
        7 => format!("udpcli://{}.invalid:{}", m.name, m.port),
        8 => format!(
            "file://{}.log{}::+{}::x{}::S={}::P={}",
            m.name,
            if m.tag { "::T" } else { "" },
            m.start,
            m.speed,
            m.swap,
            if m.wide { 8 } else { 4 }
        ),
        9 => "file://".to_owned(),
        _ => unreachable!(),
    }
}

fn inspect(kind: u8, m: &Model, path: &StreamPath) {
    match (kind, path) {
        (0, StreamPath::Serial { port, settings }) => {
            assert_eq!(port, &m.name);
            assert_eq!(
                (
                    settings.baud_rate,
                    settings.data_bits,
                    settings.parity,
                    settings.stop_bits,
                    settings.flow_control,
                    settings.read_timeout
                ),
                (
                    38_400,
                    8,
                    Parity::None,
                    1,
                    FlowControl::RtsCts,
                    Duration::from_millis(50)
                )
            );
        }
        (1, StreamPath::TcpServer { port }) => assert_eq!(*port, m.port),
        (2, StreamPath::TcpClient { host, port }) | (7, StreamPath::UdpClient { host, port }) => {
            assert_eq!(
                (host.as_str(), *port),
                (format!("{}.invalid", m.name).as_str(), m.port)
            );
        }
        (3, StreamPath::NtripClient(parts))
        | (4, StreamPath::NtripServer(parts))
        | (5, StreamPath::NtripCaster(parts)) => {
            assert_eq!(parts.user, "");
            assert_eq!(parts.password, "");
            assert_eq!(
                parts.host,
                if kind == 5 {
                    "127.0.0.1".to_owned()
                } else {
                    format!("{}.invalid", m.name)
                }
            );
            assert_eq!(parts.port, m.explicit_port.then_some(m.port));
            assert_eq!(
                parts.port_text,
                if m.explicit_port {
                    m.port.to_string()
                } else {
                    String::new()
                }
            );
            assert_eq!(parts.mountpoint, m.name);
            assert_eq!(parts.extra, "STR");
        }
        (6, StreamPath::UdpServer { address, port }) => {
            assert_eq!((*address, *port), (Ipv4Addr::LOCALHOST, m.port))
        }
        (8, StreamPath::File(parts)) => {
            assert_eq!(parts.path, format!("{}.log", m.name));
            assert_eq!(
                (
                    parts.time_tag,
                    parts.start,
                    parts.speed,
                    parts.swap_hours,
                    parts.tag_position_bytes
                ),
                (
                    m.tag,
                    m.start,
                    m.speed,
                    Some(m.swap),
                    if m.wide { 8 } else { 4 }
                )
            );
        }
        (9, StreamPath::Stdio) => {}
        _ => panic!("typed path variant"),
    }
}

fn print_path(path: &StreamPath) -> String {
    match path {
        StreamPath::Serial { port, settings } => {
            let parity = match settings.parity {
                Parity::None => "N",
                Parity::Odd => "O",
                Parity::Even => "E",
                _ => panic!("parity"),
            };
            let flow = match settings.flow_control {
                FlowControl::None => "",
                FlowControl::RtsCts => ":rts",
                _ => panic!("flow control"),
            };
            format!(
                "serial://{port}:{}:{}:{parity}:{}{flow}",
                settings.baud_rate, settings.data_bits, settings.stop_bits
            )
        }
        StreamPath::TcpServer { port } => format!("tcpsvr://:{port}"),
        StreamPath::TcpClient { host, port } => format!("tcpcli://{host}:{port}"),
        StreamPath::UdpServer { address, port } => format!("udpsvr://{address}:{port}"),
        StreamPath::UdpClient { host, port } => format!("udpcli://{host}:{port}"),
        StreamPath::NtripClient(parts)
        | StreamPath::NtripServer(parts)
        | StreamPath::NtripCaster(parts) => {
            assert!(parts.user.is_empty() && parts.password.is_empty());
            let scheme = match path {
                StreamPath::NtripClient(_) => "ntrip",
                StreamPath::NtripServer(_) => "ntrips",
                _ => "ntripc",
            };
            let port = parts.port.map(|p| format!(":{p}")).unwrap_or_default();
            format!(
                "{scheme}://{}{port}/{}:{}",
                parts.host, parts.mountpoint, parts.extra
            )
        }
        StreamPath::File(parts) => {
            let tag = if parts.time_tag { "::T" } else { "" };
            let swap = parts
                .swap_hours
                .map(|s| format!("::S={s}"))
                .unwrap_or_default();
            format!(
                "file://{}{tag}::+{}::x{}{swap}::P={}",
                parts.path, parts.start, parts.speed, parts.tag_position_bytes
            )
        }
        StreamPath::Stdio => "file://".to_owned(),
        _ => panic!("stream kind"),
    }
}

#[test]
fn all_path_variants_directions_and_formats_round_trip() {
    let strategy = (
        prop::collection::vec(b'a'..=b'z', 1..9),
        1_u16..=65535,
        0_u8..64,
        1_u8..16,
        1_u8..16,
        any::<[bool; 3]>(),
    );
    runner::check(
        64,
        0x7061_7468,
        strategy,
        |(name, port, start, speed, swap, flags)| {
            let m = Model {
                name: String::from_utf8(name).unwrap(),
                port,
                start: f64::from(start) / 4.0,
                speed: f64::from(speed) / 4.0,
                swap: f64::from(swap) / 4.0,
                tag: flags[0],
                wide: flags[1],
                explicit_port: flags[2],
            };
            for kind in 0..10 {
                for direction in [Direction::Input, Direction::Output] {
                    let allowed = match kind {
                        4 | 5 | 7 => direction == Direction::Output,
                        6 => direction == Direction::Input,
                        _ => true,
                    };
                    for format in std::iter::once(None).chain(FORMATS.iter().copied().map(Some)) {
                        let suffix = format.map(|f| format!("#{}", f.0)).unwrap_or_default();
                        let text = format!("{}{suffix}", model_text(kind, &m));
                        let result = parse_stream(&text, direction);
                        if !allowed {
                            assert!(
                                matches!(result, Err(Error::DirectionNotAllowed { direction: rejected, .. }) if rejected == direction)
                            );
                            continue;
                        }
                        let (path, parsed_format) = result.unwrap();
                        inspect(kind, &m, &path);
                        assert_eq!(parsed_format, format.map(|f| f.1));
                        let printed = format!("{}{suffix}", print_path(&path));
                        assert_eq!(printed, text);
                        assert_eq!(
                            parse_stream(&printed, direction).unwrap(),
                            (path, parsed_format)
                        );
                    }
                }
            }
            Ok(())
        },
    );
}

#[test]
fn supported_serial_choices_keep_typed_settings() {
    let rates = [
        300, 600, 1200, 2400, 4800, 9600, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800,
        921_600,
    ];
    for baud in rates {
        for bits in 5..=8 {
            for (letter, parity) in [("N", Parity::None), ("O", Parity::Odd), ("E", Parity::Even)] {
                for stop in [1, 2] {
                    for (suffix, flow) in [("", FlowControl::None), (":rts", FlowControl::RtsCts)] {
                        let text = format!("serial://PORT:{baud}:{bits}:{letter}:{stop}{suffix}");
                        for direction in [Direction::Input, Direction::Output] {
                            let (path, format) = parse_stream(&text, direction).unwrap();
                            let StreamPath::Serial { settings, .. } = &path else {
                                panic!("serial kind");
                            };
                            assert_eq!(
                                (
                                    settings.baud_rate,
                                    settings.data_bits,
                                    settings.parity,
                                    settings.stop_bits,
                                    settings.flow_control
                                ),
                                (baud, bits, parity, stop, flow)
                            );
                            assert_eq!(print_path(&path), text);
                            assert_eq!(
                                parse_stream(&print_path(&path), direction).unwrap(),
                                (path, format)
                            );
                        }
                    }
                }
            }
        }
    }
}
