//! Use of the stream path API from another crate (epic RR-82, rule E12): the values
//! that the public types cannot be built from by a struct expression.

use rtklib2_stream::path::{Direction, StreamFormat, StreamPath, parse_stream};
use rtklib2_stream::serial::{FlowControl, Parity, SerialSettings};

#[test]
fn serial_settings_are_built_with_default() {
    let mut settings = SerialSettings::default();
    settings.data_bits = 7;
    settings.parity = Parity::Even;
    settings.stop_bits = 2;
    settings.flow_control = FlowControl::RtsCts;
    assert_eq!(settings.data_bits, 7);
    assert_eq!(settings.baud_rate, 38_400);
}

#[test]
fn ntrip_and_file_parts_come_from_the_parser() {
    let (path, format) =
        parse_stream("ntrip://user:pw@host:2101/MNT#rtcm3", Direction::Input).expect("ntrip text");
    assert_eq!(format, Some(StreamFormat::Rtcm3));
    match path {
        StreamPath::NtripClient(parts) => {
            assert_eq!(parts.user, "user");
            assert_eq!(parts.password, "pw");
            assert_eq!(parts.host, "host");
            assert_eq!(parts.port, Some(2101));
            assert_eq!(parts.mountpoint, "MNT");
            assert_eq!(parts.extra, "");
        }
        other => panic!("unexpected {other:?}"),
    }
    let (path, format) =
        parse_stream("log.ubx::T::S=1::P=8", Direction::Output).expect("file text");
    assert_eq!(format, None);
    match path {
        StreamPath::File(parts) => {
            assert_eq!(parts.path, "log.ubx");
            assert!(parts.time_tag);
            assert_eq!(parts.swap_hours, Some(1.0));
            assert_eq!(parts.tag_position_bytes, 8);
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn serial_text_gives_settings() {
    let (path, _) =
        parse_stream("serial://ttyACM0:115200:8:N:1:rts", Direction::Input).expect("serial text");
    match path {
        StreamPath::Serial { port, settings } => {
            assert_eq!(port, "ttyACM0");
            assert_eq!(settings.baud_rate, 115_200);
            assert_eq!(settings.flow_control, FlowControl::RtsCts);
        }
        other => panic!("unexpected {other:?}"),
    }
}
