use super::*;

// Expected values of this module are worked out by hand from the RTKLIB-EX source
// and its help text (read), not from C output. A test of a known difference (KD-P1
// to KD-P11 of `crate::path`) follows the rule of this parser. The tests do not
// count for the port map column `check`.

fn ok(text: &str, direction: Direction) -> (StreamPath, Option<StreamFormat>) {
    parse_stream(text, direction).unwrap_or_else(|error| panic!("{text}: {error}"))
}

fn path(text: &str, direction: Direction) -> StreamPath {
    ok(text, direction).0
}

fn ntrip(
    user: &str,
    password: &str,
    host: &str,
    port: Option<u16>,
    mount: &str,
    extra: &str,
) -> NtripPath {
    NtripPath {
        user: user.to_owned(),
        password: password.to_owned(),
        host: host.to_owned(),
        port,
        port_text: port.map(|port| port.to_string()).unwrap_or_default(),
        mountpoint: mount.to_owned(),
        extra: extra.to_owned(),
    }
}

fn serial(
    port: &str,
    rate: u32,
    bits: u8,
    parity: Parity,
    stop: u8,
    flow: FlowControl,
) -> StreamPath {
    StreamPath::Serial {
        port: port.to_owned(),
        settings: SerialSettings {
            baud_rate: rate,
            data_bits: bits,
            parity,
            stop_bits: stop,
            flow_control: flow,
            ..SerialSettings::default()
        },
    }
}

fn file(path: &str) -> FilePath {
    FilePath {
        path: path.to_owned(),
        time_tag: false,
        start: 0.0,
        speed: 1.0,
        swap_hours: None,
        tag_position_bytes: 4,
    }
}

// Each format name gives its format; no `#` gives none.
#[test]
fn format_names() {
    let names = [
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
    assert_eq!(names.len(), 13);
    for (name, format) in names {
        let (parsed, found) = ok(&format!("tcpcli://host:1#{name}"), Direction::Input);
        assert_eq!(found, Some(format), "{name}");
        assert_eq!(
            parsed,
            StreamPath::TcpClient {
                host: "host".to_owned(),
                port: 1
            }
        );
    }
    assert_eq!(ok("tcpcli://host:1", Direction::Input).1, None);
    // The last `#` starts the name.
    let (parsed, found) = ok("a#b.ubx#ubx", Direction::Input);
    assert_eq!(parsed, StreamPath::File(file("a#b.ubx")));
    assert_eq!(found, Some(StreamFormat::Ubx));
    // Known difference KD-P2 of `crate::path`: `#cnav` is disabled in RTKLIB-EX,
    // which keeps the name in the path; here it is an unknown format.
    assert_eq!(
        parse_stream("x#cnav", Direction::Input)
            .unwrap_err()
            .to_string(),
        "unknown stream format: cnav"
    );
}

// Empty text is standard input or output; no `://` is a file.
#[test]
fn stdio_and_plain_file() {
    assert_eq!(ok("", Direction::Input), (StreamPath::Stdio, None));
    assert_eq!(ok("", Direction::Output), (StreamPath::Stdio, None));
    assert_eq!(
        ok("#rtcm3", Direction::Output),
        (StreamPath::Stdio, Some(StreamFormat::Rtcm3))
    );
    assert_eq!(
        path("log.ubx", Direction::Output),
        StreamPath::File(file("log.ubx"))
    );
    assert_eq!(
        path("file://dir/log.ubx", Direction::Input),
        StreamPath::File(file("dir/log.ubx"))
    );
}

// The file options and their defaults.
#[test]
fn file_options() {
    let mut expected = file("a.ubx");
    expected.time_tag = true;
    expected.start = 12.5;
    expected.speed = 2.0;
    expected.swap_hours = Some(0.5);
    expected.tag_position_bytes = 8;
    assert_eq!(
        path("a.ubx::T::+12.5::x2::S=0.5::P=8", Direction::Input),
        StreamPath::File(expected.clone())
    );
    assert_eq!(
        path("file://a.ubx::P=8::S=0.5::x2::+12.5::T", Direction::Input),
        StreamPath::File(expected)
    );
    // Each option left out gives its default.
    let mut only_start = file("a.ubx");
    only_start.start = 3.0;
    assert_eq!(
        path("a.ubx::+3", Direction::Input),
        StreamPath::File(only_start)
    );
    let mut only_tag = file("a.ubx");
    only_tag.time_tag = true;
    assert_eq!(
        path("a.ubx::T", Direction::Input),
        StreamPath::File(only_tag)
    );
    let mut only_speed = file("a.ubx");
    only_speed.speed = 0.25;
    assert_eq!(
        path("a.ubx::x0.25", Direction::Input),
        StreamPath::File(only_speed)
    );
    let mut only_size = file("a.ubx");
    only_size.tag_position_bytes = 8;
    assert_eq!(
        path("a.ubx::P=8", Direction::Input),
        StreamPath::File(only_size)
    );
    // A start or swap that is not positive becomes 0.
    assert_eq!(
        path("a.ubx::+-5::S=-1", Direction::Input),
        StreamPath::File(file("a.ubx"))
    );
    assert_eq!(
        path("a.ubx::S=0", Direction::Input),
        StreamPath::File(file("a.ubx"))
    );
    // A Windows drive letter is no option.
    assert_eq!(
        path(r"C:\data\a.ubx::T", Direction::Input),
        StreamPath::File({
            let mut f = file(r"C:\data\a.ubx");
            f.time_tag = true;
            f
        })
    );
}

// Known differences KD-P7 and KD-P10 of the module documentation of `crate::path`: an
// unknown, bad or empty-path option is an error here; RTKLIB-EX ignores it or uses
// standard input or output.
#[test]
fn file_option_errors() {
    for text in [
        "a::Q",
        "a::+",
        "a::+x",
        "a::xfast",
        "a::S=",
        "a::P=5",
        "a::P=",
        "a::",
        "a::T::",
        "a::x1e999",
        "a::xnan",
        "::T",
        "file://::x2",
        "file://::T",
    ] {
        assert!(
            matches!(
                parse_stream(text, Direction::Input),
                Err(Error::InvalidPathPart { .. })
            ),
            "{text}"
        );
    }
}

// The serial forms of the help of `str2str` and the defaults.
#[test]
fn serial_forms_and_defaults() {
    use FlowControl as F;
    use Parity as P;
    let table = [
        (
            "serial://ttyUSB0",
            serial("ttyUSB0", 115_200, 8, P::None, 1, F::None),
        ),
        (
            "serial://ttyUSB0:9600",
            serial("ttyUSB0", 9600, 8, P::None, 1, F::None),
        ),
        (
            "serial://ttyUSB0:921600:7",
            serial("ttyUSB0", 921_600, 7, P::None, 1, F::None),
        ),
        (
            "serial://COM3:300:5:O",
            serial("COM3", 300, 5, P::Odd, 1, F::None),
        ),
        (
            "serial://COM3:38400:6:e:2",
            serial("COM3", 38_400, 6, P::Even, 2, F::None),
        ),
        (
            "serial://ttyS1:230400:8:N:1:rts",
            serial("ttyS1", 230_400, 8, P::None, 1, F::RtsCts),
        ),
        // Parity is made upper case.
        (
            "serial://ttyS1:115200:8:n:2:rts",
            serial("ttyS1", 115_200, 8, P::None, 2, F::RtsCts),
        ),
        // An empty field takes its default (KD-P9 of `crate::path`).
        (
            "serial://ttyS1::7",
            serial("ttyS1", 115_200, 7, P::None, 1, F::None),
        ),
    ];
    for (text, expected) in table {
        assert_eq!(path(text, Direction::Input), expected, "{text}");
    }
    // The 13 values of the Linux list, written out.
    for rate in [
        300, 600, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
    ] {
        let text = format!("serial://p:{rate}");
        assert!(matches!(
            path(&text, Direction::Output),
            StreamPath::Serial { settings, .. } if settings.baud_rate == rate
        ));
    }
    // Read timeout stays the default.
    match path("serial://p:9600", Direction::Input) {
        StreamPath::Serial { settings, .. } => {
            assert_eq!(
                settings.read_timeout,
                SerialSettings::default().read_timeout
            );
        }
        other => panic!("{other:?}"),
    }
}

// Known differences KD-P5, KD-P9 and KD-P11 of the module documentation of
// `crate::path`: data bits, parity and stop bits outside their lists, a text that is
// not digits and a field after an empty one are errors here; RTKLIB-EX takes a
// default or the digits before the first other byte. A flow control text other than
// `rts` is an error here too; RTKLIB-EX turns flow control off for it. A baud rate
// outside the list is an error in both.
#[test]
fn serial_errors() {
    let setting = |text: &str, name: &str, value: &str| match parse_stream(text, Direction::Input) {
        Err(Error::InvalidSerialSetting {
            setting,
            value: found,
        }) => {
            assert_eq!((setting, found.as_str()), (name, value), "{text}");
        }
        other => panic!("{text}: {other:?}"),
    };
    // Rates outside the list.
    setting("serial://p:115201", "baud rate", "115201");
    setting("serial://p:0", "baud rate", "0");
    setting("serial://p:fast", "baud rate", "fast");
    setting("serial://p:-9600", "baud rate", "-9600");
    setting("serial://p:1843200", "baud rate", "1843200");
    setting("serial://p:9600:4", "data bits", "4");
    setting("serial://p:9600:9", "data bits", "9");
    setting("serial://p:9600:x", "data bits", "x");
    setting("serial://p:9600:8:X", "parity", "X");
    setting("serial://p:9600:8:NO", "parity", "NO");
    setting("serial://p:9600:8:N:3", "stop bits", "3");
    setting("serial://p:9600:8:N:0", "stop bits", "0");
    setting("serial://p:9600:8:N:1:cts", "flow control", "cts");
    setting("serial://p:9600:8:N:1:RTS", "flow control", "RTS");
    for text in [
        "serial://",
        "serial://:9600",
        "serial://p:9600:8:N:1:rts:extra",
    ] {
        assert!(
            matches!(
                parse_stream(text, Direction::Input),
                Err(Error::InvalidPathPart { .. })
            ),
            "{text}"
        );
    }
    // Serial `#port` (the help of `str2str` allows `#tcp_port` before the format) is
    // not supported, with or without a format after it.
    for text in [
        "serial://p:9600#4000",
        "serial://p#4000",
        "serial://p#4000#ubx",
        "serial://p:115200#4000#ubx",
    ] {
        assert!(
            matches!(
                parse_stream(text, Direction::Output),
                Err(Error::SerialTcpPort(port)) if port == "4000"
            ),
            "{text}"
        );
    }
    // Any field after an empty one is checked.
    for text in [
        "serial://p:9600:8:N:1:rts::junk",
        "serial://p:9600:8:N:1::junk",
        "serial://p:9600:8:N:1:::x",
    ] {
        assert!(
            matches!(
                parse_stream(text, Direction::Input),
                Err(Error::InvalidPathPart { .. })
            ),
            "{text}"
        );
    }
    // Empty fields at the end are fine.
    assert!(parse_stream("serial://p:9600:8:N:1:rts:::", Direction::Input).is_ok());
    // A format name after it still works.
    assert_eq!(
        ok("serial://p:9600#ubx", Direction::Input).1,
        Some(StreamFormat::Ubx)
    );
}

// The TCP and UDP forms of the help of `str2str`.
#[test]
fn tcp_and_udp_forms() {
    assert_eq!(
        path("tcpsvr://:5000", Direction::Output),
        StreamPath::TcpServer { port: 5000 }
    );
    assert_eq!(
        path("tcpcli://base.example:2101", Direction::Input),
        StreamPath::TcpClient {
            host: "base.example".to_owned(),
            port: 2101
        }
    );
    assert_eq!(
        path("udpsvr://:65535", Direction::Input),
        StreamPath::UdpServer {
            address: Ipv4Addr::UNSPECIFIED,
            port: 65535
        }
    );
    assert_eq!(
        path("udpcli://192.0.2.7:1", Direction::Output),
        StreamPath::UdpClient {
            host: "192.0.2.7".to_owned(),
            port: 1
        }
    );
    // Both directions are fine for tcpsvr and tcpcli.
    assert!(parse_stream("tcpsvr://:5000", Direction::Input).is_ok());
    assert!(parse_stream("tcpcli://h:5", Direction::Output).is_ok());
}

// Bind grammar and omitted-host default of KD-P8 of `crate::path`; no socket
// opened.
#[test]
fn udp_bind_host_forms() {
    for (text, address) in [
        ("udpsvr://:5000", Ipv4Addr::UNSPECIFIED),
        ("udpsvr://0.0.0.0:5000", Ipv4Addr::UNSPECIFIED),
        ("udpsvr://127.0.0.1:5000", Ipv4Addr::LOCALHOST),
        ("udpsvr://203.0.113.7:5000", Ipv4Addr::new(203, 0, 113, 7)),
    ] {
        assert_eq!(
            path(text, Direction::Input),
            StreamPath::UdpServer {
                address,
                port: 5000
            }
        );
    }
    assert_eq!(
        ok("udpsvr://127.0.0.1:5000#ubx", Direction::Input).1,
        Some(StreamFormat::Ubx)
    );
    // Empty parsed parts retain their existing meaning, including markers.
    for text in [
        "udpsvr://@:5",
        "udpsvr://@127.0.0.1:5/",
        "udpsvr://127.0.0.1:5/:",
    ] {
        assert!(parse_stream(text, Direction::Input).is_ok(), "{text}");
    }
}

// Known differences KD-P1, KD-P8 and KD-P11 of the module documentation of
// `crate::path`: a host that is not a numeric IPv4 address, a user, a password and a
// mountpoint are errors here, where RTKLIB-EX ignores them; a port of 0 or above
// 65535 is an error here, where RTKLIB-EX gives it to the socket call; `udpsvr` as
// output and `udpcli` as input are errors here, where RTKLIB-EX does not check the
// direction. A missing port or a port that is not digits is an error in both.
#[test]
fn udp_bind_host_errors() {
    for text in [
        "udpsvr://localhost:5",
        "udpsvr://127.0.0:5",
        "udpsvr://127.0.0.256:5",
        "udpsvr://127.00.0.1:5",
        "udpsvr:// 127.0.0.1:5",
        "udpsvr://[::1]:5",
        "udpsvr://2001:db8::1:5",
        "udpsvr://host:bad",
    ] {
        assert!(matches!(parse_stream(text, Direction::Input),
            Err(Error::InvalidPathPart { part: "host", text }) if text.is_empty()));
    }
    for (suffix, expected) in [
        ("", ""),
        (":", ""),
        (":0", "0"),
        (":65536", "65536"),
        (":bad", ""),
    ] {
        assert!(
            matches!(parse_stream(&format!("udpsvr://127.0.0.1{suffix}"), Direction::Input),
            Err(Error::InvalidPort(text)) if text == expected)
        );
    }
    for (text, expected_part, expected_text) in [
        ("udpsvr://user:pw@127.0.0.1:0", "user and password", ""),
        ("udpsvr://:pw@127.0.0.1:5", "user and password", ""),
        ("udpsvr://127.0.0.1:bad/m", "mountpoint", "m"),
        ("udpsvr://127.0.0.1:5/:text", "mountpoint", ""),
    ] {
        match parse_stream(text, Direction::Input) {
            Err(Error::InvalidPathPart { part, text }) => {
                assert_eq!((part, text.as_str()), (expected_part, expected_text))
            }
            other => panic!("expected sanitized part error: {other:?}"),
        }
    }
    for text in ["udpsvr://:5", "udpsvr://127.0.0.1:5"] {
        assert!(matches!(
            parse_stream(text, Direction::Output),
            Err(Error::DirectionNotAllowed {
                scheme: "udpsvr",
                direction: Direction::Output
            })
        ));
    }
    assert!(parse_stream("udpcli://127.0.0.1:5", Direction::Output).is_ok());
    assert!(matches!(
        parse_stream("udpcli://127.0.0.1:5", Direction::Input),
        Err(Error::DirectionNotAllowed {
            scheme: "udpcli",
            direction: Direction::Input
        })
    ));
}

#[test]
fn tcp_and_udp_errors() {
    let both = &[Direction::Input, Direction::Output][..];
    // Required ports and strict digits: KD-P8 and KD-P11 of `crate::path`.
    for (text, directions, expected) in [
        ("tcpsvr://", both, ""),
        ("tcpsvr://:", both, ""),
        ("tcpsvr://:0", both, "0"),
        ("tcpsvr://:65536", both, "65536"),
        ("tcpsvr://:-1", both, ""),
        ("tcpsvr://:+80", both, ""),
        ("tcpsvr://:80x", both, ""),
        ("tcpcli://h", both, ""),
        ("tcpcli://h:", both, ""),
        ("udpsvr://:x", &[Direction::Input][..], ""),
        ("udpcli://h:99999", &[Direction::Output][..], "99999"),
    ] {
        for &direction in directions {
            let result = parse_stream(text, direction);
            assert!(
                matches!(&result, Err(Error::InvalidPort(port)) if port == expected),
                "{text}, {direction:?}: {result:?}"
            );
        }
    }
    for (text, directions) in [
        ("tcpsvr://host:5000", both),
        ("tcpsvr://127.0.0.1:5000", both),
        ("tcpcli://:5000", both),
        ("tcpcli://u:p@h:5", both),
        ("tcpcli://h:5/m", both),
        ("udpsvr://h:5", &[Direction::Input][..]),
        ("udpcli://:5", &[Direction::Output][..]),
        ("tcpsvr://:5/m:x", both),
    ] {
        for &direction in directions {
            let result = parse_stream(text, direction);
            assert!(
                matches!(result, Err(Error::InvalidPathPart { .. })),
                "{text}, {direction:?}: {result:?}"
            );
        }
    }
}

#[test]
fn ntrip_password_presence_and_public_values() {
    let cases = [
        ("host:2101/MNT:str", "", None, ""),
        ("user@host:2101/MNT:str", "user", None, ""),
        ("@host:2101/MNT:str", "", None, ""),
        ("user:@host:2101/MNT:str", "user", Some(""), ""),
        (":@host:2101/MNT:str", "", Some(""), ""),
        ("user:pw@host:2101/MNT:str", "user", Some("pw"), "pw"),
        (":pw@host:2101/MNT:str", "", Some("pw"), "pw"),
        ("user:p:q@host:2101/MNT:str", "user", Some("p:q"), "p:q"),
        (
            "user:p@ss:w@rd@host:2101/MNT:str",
            "user",
            Some("p@ss:w@rd"),
            "p@ss:w@rd",
        ),
        ("user:p/q@host:2101/MNT:str", "user", Some("p/q"), "p/q"),
    ];
    for (text, user, password, public_password) in cases {
        let parts = split_tcp_path(text);
        assert_eq!(parts.user, user);
        assert_eq!(parts.password, password);
        assert_eq!(
            (parts.host, parts.port, parts.mountpoint, parts.extra),
            ("host", "2101", "MNT", "str")
        );
        let public = ntrip_path(text, true, false).unwrap();
        assert_eq!(public.user, user);
        assert_eq!(public.password, public_password);
    }
}

// Known difference KD-P8 of the module documentation of `crate::path`: user and
// password fields of a plain socket text are errors here; RTKLIB-EX ignores them.
#[test]
fn tcp_and_proxy_empty_password_fields() {
    for text in ["host:2101", "@host:2101", ":@host:2101"] {
        assert_eq!(plain_tcp(text, true).unwrap(), ("host".to_owned(), 2101));
    }
    for text in [":2101", "@:2101", ":@:2101"] {
        assert_eq!(plain_tcp(text, false).unwrap(), (String::new(), 2101));
    }
    for text in [
        "user@host:2101",
        "user:@host:2101",
        "user:pw@host:2101",
        ":pw@host:2101",
    ] {
        assert!(matches!(plain_tcp(text, true),
            Err(Error::InvalidPathPart { part: "user and password", text })
                if text.is_empty()));
    }
}

// The NTRIP forms of the help of `str2str`.
#[test]
fn ntrip_forms() {
    let table = [
        (
            "ntrip://u:p@host:2101/MNT:str",
            Direction::Input,
            ntrip("u", "p", "host", Some(2101), "MNT", "str"),
        ),
        (
            "ntrip://u:p@host:2101/MNT",
            Direction::Input,
            ntrip("u", "p", "host", Some(2101), "MNT", ""),
        ),
        (
            "ntrip://u:p@host:2101",
            Direction::Input,
            ntrip("u", "p", "host", Some(2101), "", ""),
        ),
        (
            "ntrip://u:p@host/MNT",
            Direction::Input,
            ntrip("u", "p", "host", None, "MNT", ""),
        ),
        (
            "ntrip://u@host:80/MNT",
            Direction::Input,
            ntrip("u", "", "host", Some(80), "MNT", ""),
        ),
        (
            "ntrip://host:2101/MNT",
            Direction::Input,
            ntrip("", "", "host", Some(2101), "MNT", ""),
        ),
        (
            "ntrip://host",
            Direction::Input,
            ntrip("", "", "host", None, "", ""),
        ),
        // The user part is left out but its `@` stays.
        (
            "ntrip://:p@host/MNT",
            Direction::Input,
            ntrip("", "p", "host", None, "MNT", ""),
        ),
        // Password with `@` and `:` (last `@`, first `:`).
        (
            "ntrip://u:p@ss:w@rd@host:2101/MNT",
            Direction::Input,
            ntrip("u", "p@ss:w@rd", "host", Some(2101), "MNT", ""),
        ),
        (
            "ntrip://u:p:q@host/MNT",
            Direction::Input,
            ntrip("u", "p:q", "host", None, "MNT", ""),
        ),
        // A `/` in the password stays before the last `@`.
        (
            "ntrip://u:p/q@host/MNT",
            Direction::Input,
            ntrip("u", "p/q", "host", None, "MNT", ""),
        ),
        // String with `:` (first `:` after the `/`).
        (
            "ntrip://host/MNT:a:b",
            Direction::Input,
            ntrip("", "", "host", None, "MNT", "a:b"),
        ),
        (
            "ntrips://:pw@host:80/MNT:str",
            Direction::Output,
            ntrip("", "pw", "host", Some(80), "MNT", "str"),
        ),
        (
            "ntrips://host:80/MNT:str",
            Direction::Output,
            ntrip("", "", "host", Some(80), "MNT", "str"),
        ),
        (
            "ntrips://:pw@host/MNT",
            Direction::Output,
            ntrip("", "pw", "host", None, "MNT", ""),
        ),
        (
            "ntripc://u:p@:2101/MNT:tbl",
            Direction::Output,
            ntrip("u", "p", "", Some(2101), "MNT", "tbl"),
        ),
        (
            "ntripc://:2101/MNT",
            Direction::Output,
            ntrip("", "", "", Some(2101), "MNT", ""),
        ),
        (
            "ntripc:///MNT",
            Direction::Output,
            ntrip("", "", "", None, "MNT", ""),
        ),
    ];
    for (text, direction, expected) in table {
        let kind = match path(text, direction) {
            StreamPath::NtripClient(parts)
            | StreamPath::NtripServer(parts)
            | StreamPath::NtripCaster(parts) => parts,
            other => panic!("{text}: {other:?}"),
        };
        assert_eq!(kind, expected, "{text}");
    }
    assert!(matches!(
        path("ntrip://h", Direction::Input),
        StreamPath::NtripClient(_)
    ));
    assert!(matches!(
        path("ntrips://h/m", Direction::Output),
        StreamPath::NtripServer(_)
    ));
    assert!(matches!(
        path("ntripc://:1/m", Direction::Output),
        StreamPath::NtripCaster(_)
    ));
    // Long parts are kept whole (KD-P6 of `crate::path`).
    let long = "m".repeat(300);
    match path(&format!("ntrip://h/{long}"), Direction::Input) {
        StreamPath::NtripClient(parts) => assert_eq!(parts.mountpoint, long),
        other => panic!("{other:?}"),
    }
}

#[test]
fn ntrip_port_text_is_kept_as_typed() {
    // RTKLIB-EX keeps the port text and an empty one gives the default port.
    let cases = [
        ("ntrip://host:02101/MNT", Some(2101), "02101"),
        ("ntrip://host:2101/MNT", Some(2101), "2101"),
        ("ntrip://host/MNT", None, ""),
        ("ntrip://host:/MNT", None, ""),
    ];
    for (text, port, port_text) in cases {
        match parse_stream(text, Direction::Input).unwrap().0 {
            StreamPath::NtripClient(path) => {
                assert_eq!(path.port, port, "{text}");
                assert_eq!(path.port_text, port_text, "{text}");
            }
            other => panic!("{text}: {other:?}"),
        }
    }
}

// Known differences KD-P8 and KD-P11 of the module documentation of
// `crate::path`: the port and part errors follow the rule of this parser.
#[test]
fn ntrip_errors() {
    for text in [
        "ntrip://h:0",
        "ntrip://h:70000",
        "ntrip://h:x/m",
        "ntrips://h:-5/m",
        "ntripc://:x/m",
    ] {
        let result =
            parse_stream(text, Direction::Output).or_else(|_| parse_stream(text, Direction::Input));
        assert!(
            matches!(result, Err(Error::InvalidPort(_))),
            "{text}: {result:?}"
        );
    }
    // A client and a server need a host; a caster needs a mountpoint and has no host.
    for text in [
        "ntrip://",
        "ntrip://:2101/m",
        "ntrips:///m",
        "ntripc://:2101",
        "ntripc://host:2101/m",
    ] {
        let result =
            parse_stream(text, Direction::Output).or_else(|_| parse_stream(text, Direction::Input));
        assert!(
            matches!(result, Err(Error::InvalidPathPart { .. })),
            "{text}: {result:?}"
        );
    }
}

// RTKLIB-EX compares 4 to 6 characters; this parser compares the whole scheme
// (KD-P3 of `crate::path`).
#[test]
fn unknown_schemes() {
    for scheme in [
        "ftp", "http", "serialx", "ntripq", "NTRIP", "tcp", "udp", "fil", "",
    ] {
        let text = format!("{scheme}://x:1");
        match parse_stream(&text, Direction::Input) {
            Err(Error::UnknownScheme(found)) => assert_eq!(found, scheme),
            other => panic!("{text}: {other:?}"),
        }
    }
}

// Known difference KD-P2 of the module documentation of `crate::path`: a name of
// ASCII letters and digits that is no format name is an error here.
#[test]
fn unknown_formats() {
    for text in [
        "tcpcli://h:1#RTCM3",
        "tcpcli://h:1#rtcm",
        "a.ubx#xyz",
        "tcpcli://h:1#4000",
        "#cnav",
    ] {
        assert!(
            matches!(
                parse_stream(text, Direction::Input),
                Err(Error::UnknownFormat(_))
            ),
            "{text}"
        );
    }
}

// A name that is empty or has a byte that is not a letter or digit stays in the
// path, as RTKLIB-EX keeps an unknown name (KD-P2 of `crate::path`).
#[test]
fn unknown_name_with_other_bytes_stays_in_the_path() {
    let (parsed, format) = ok("ntrip://user:pw#1@host:2101/M", Direction::Input);
    assert_eq!(format, None);
    assert!(matches!(
        parsed,
        StreamPath::NtripClient(parts)
            if parts == ntrip("user", "pw#1", "host", Some(2101), "M", "")
    ));
    for (text, name) in [("rec#raw.ubx", "rec#raw.ubx"), ("rec#", "rec#")] {
        assert_eq!(
            ok(text, Direction::Output),
            (StreamPath::File(file(name)), None),
            "{text}"
        );
    }
    assert!(matches!(
        parse_stream("rec#xyz", Direction::Output),
        Err(Error::UnknownFormat(name)) if name == "xyz"
    ));
}

// `file://` with nothing behind it is standard input or output, as the empty text.
#[test]
fn file_scheme_with_empty_path_is_stdio() {
    assert_eq!(ok("file://", Direction::Input), (StreamPath::Stdio, None));
    assert_eq!(
        ok("file://#ubx", Direction::Output),
        (StreamPath::Stdio, Some(StreamFormat::Ubx))
    );
}

// The `-log` text is a file path with the file options. An empty path and an
// unknown option are errors: known differences KD-P10 and KD-P7 of the module
// documentation of `crate::path`, the rule of rtklib2.
#[test]
fn log_text_is_a_file_path() {
    let mut tagged = file("a.log");
    tagged.time_tag = true;
    assert_eq!(parse_file_path("a.log::T").unwrap(), tagged);
    assert_eq!(parse_file_path("a#ubx.log").unwrap(), file("a#ubx.log"));
    assert_eq!(
        parse_file_path("file://a.log").unwrap(),
        file("file://a.log")
    );
    assert_eq!(parse_file_path("a#rtcm3").unwrap(), file("a#rtcm3"));
    for text in ["", "::T", "a.log::Q"] {
        assert!(
            matches!(parse_file_path(text), Err(Error::InvalidPathPart { .. })),
            "{text}"
        );
    }
}

// Help of `str2str`: ntrips, ntripc and udpcli only out; udpsvr only in. Known
// difference KD-P1 of `crate::path`: the other direction is an error here.
#[test]
fn directions() {
    let output_only = [
        ("ntrips://h/m", "ntrips"),
        ("ntripc://:1/m", "ntripc"),
        ("udpcli://h:1", "udpcli"),
    ];
    for (text, scheme) in output_only {
        assert!(parse_stream(text, Direction::Output).is_ok(), "{text}");
        match parse_stream(text, Direction::Input) {
            Err(Error::DirectionNotAllowed {
                scheme: found,
                direction,
            }) => {
                assert_eq!((found, direction), (scheme, Direction::Input));
            }
            other => panic!("{text}: {other:?}"),
        }
    }
    assert!(parse_stream("udpsvr://:1", Direction::Input).is_ok());
    match parse_stream("udpsvr://:1", Direction::Output) {
        Err(Error::DirectionNotAllowed { scheme, direction }) => {
            assert_eq!((scheme, direction), ("udpsvr", Direction::Output));
        }
        other => panic!("{other:?}"),
    }
    // The other kinds take both directions.
    for text in [
        "",
        "a.ubx",
        "serial://p",
        "tcpsvr://:1",
        "tcpcli://h:1",
        "ntrip://h/m",
        "file://a",
    ] {
        assert!(parse_stream(text, Direction::Input).is_ok(), "{text}");
        assert!(parse_stream(text, Direction::Output).is_ok(), "{text}");
    }
}

// No password in a `Debug` text of a path or of an error.
#[test]
fn debug_has_no_password() {
    // Made-up word. A `#` cuts it in two pieces; no error may hold either piece.
    const PASSWORD: &str = "s3cr3tPW";
    const PIECES: [&str; 2] = ["s3cr", "3tPW"];
    for (text, direction) in [
        (
            format!("ntrip://user:{PASSWORD}@host:2101/MNT"),
            Direction::Input,
        ),
        (format!("ntrips://:{PASSWORD}@host/MNT"), Direction::Output),
        (
            format!("ntripc://user:{PASSWORD}@:2101/MNT"),
            Direction::Output,
        ),
    ] {
        let (parsed, _) = ok(&text, direction);
        let shown = format!("{parsed:?} {parsed:#?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(shown.contains("NtripPath"), "{shown}");
    }
    // The user stays in the text.
    let (parsed, _) = ok("ntrip://alice:pw@host/m", Direction::Input);
    assert!(format!("{parsed:?}").contains("alice"));
    // An error text has no password either, also with a bad port.
    for text in [
        format!("ntrip://user:{PASSWORD}@host:99999/MNT"),
        format!("ntripc://user:{PASSWORD}@host:1/MNT"),
        format!("tcpcli://user:{PASSWORD}@host:1"),
        format!("ntrips://user:{PASSWORD}@host:1/MNT#bad"),
    ] {
        let error = parse_stream(&text, Direction::Output).unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(PASSWORD), "{shown}");
    }
    // Best effort, no promise (module doc, Passwords): a secret typed where
    // RTKLIB-EX reads no password. A port that is not digits, a scheme that is no
    // name and a format text that is not letters and digits are not shown.
    for text in [
        // No `@`: RTKLIB-EX reads the secret as the port; it is not digits, so
        // the error hides it.
        format!("ntrip://user:{PASSWORD}/MNT"),
        format!("ntrips://user:{PASSWORD}/MNT"),
        format!("ntripc://user:{PASSWORD}/MNT"),
        // The password stands in the scheme part.
        format!("user:{PASSWORD}@host://MNT"),
        "user:s3cr#3tPW@host://MNT".to_owned(),
        // Bad format name behind a path with a `#` in the password.
        "ntripc://user:s3cr#3tPW@host:1/MNT#nofmt".to_owned(),
        "ntrip://user:s3cr#3tPW@host:1/MNT#nofmt".to_owned(),
    ] {
        for direction in [Direction::Input, Direction::Output] {
            let Err(error) = parse_stream(&text, direction) else {
                continue;
            };
            let shown = format!("{error} {error:?} {error:#?}");
            for piece in PIECES {
                assert!(!shown.contains(piece), "{text}: {shown}");
            }
        }
    }
    // A `#` inside the password: RTKLIB-EX keeps the text, so the
    // password reaches the parts whole and `Debug` still hides it.
    for (text, direction) in [
        ("ntrip://user:s3cr#3tPW@host:2101/MNT", Direction::Input),
        ("ntrips://user:s3cr#3tPW@host:2101/MNT", Direction::Output),
        ("ntripc://user:s3cr#3tPW@:2101/MNT", Direction::Output),
    ] {
        let (parsed, format) = ok(text, direction);
        assert_eq!(format, None, "{text}");
        let host = if text.starts_with("ntripc") {
            ""
        } else {
            "host"
        };
        let parts = match &parsed {
            StreamPath::NtripClient(parts)
            | StreamPath::NtripServer(parts)
            | StreamPath::NtripCaster(parts) => parts,
            other => panic!("{text}: {other:?}"),
        };
        assert_eq!(
            *parts,
            ntrip("user", "s3cr#3tPW", host, Some(2101), "MNT", ""),
            "{text}"
        );
        let shown = format!("{parsed:?} {parsed:#?}");
        for piece in PIECES {
            assert!(!shown.contains(piece), "{shown}");
        }
    }
    // A `#` in the password and a format name after it.
    let (parsed, format) = ok("ntrip://user:pw#1@host/M#rtcm3", Direction::Input);
    assert_eq!(format, Some(StreamFormat::Rtcm3));
    assert!(matches!(
        parsed,
        StreamPath::NtripClient(parts) if parts == ntrip("user", "pw#1", "host", None, "M", "")
    ));
    // A `#` in the password and a bad format name: the name has only letters and
    // digits, so it is no part of the password; it is an error with that name.
    assert!(matches!(
        parse_stream("ntrip://user:pw#1@host/M#xyz", Direction::Input),
        Err(Error::UnknownFormat(name)) if name == "xyz"
    ));
}
