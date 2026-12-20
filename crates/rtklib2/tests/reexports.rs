//! These tests use public API paths through one library dependency.
//! They use deterministic calls and transport type checks.

use rtklib2::stream::stream::ByteStream;

#[test]
fn format_modules() -> Result<(), Box<dyn std::error::Error>> {
    rtklib2::convert::options::InputFormat::Ubx.check_receiver_options("-MULTICODE")?;
    let mut values = rtklib2::keywords::KeywordValues::default();
    values.rover = "rover".into();
    assert_eq!(
        rtklib2::keywords::replace_keywords("%r.ubx", &values)?,
        "rover.ubx"
    );

    let navigation = rtklib2::navmsg::galileo_inav::GalileoInav::new();
    assert!(navigation.ionosphere().is_none());
    assert!(rtklib2::nmea::gga_empty().starts_with("$GPGGA,"));

    let mut decoder = rtklib2::ubx::decoder::UbxDecoder::new();
    let mut events: Vec<rtklib2::raw::RawEvent> = Vec::new();
    rtklib2::raw::RawDecoder::push_bytes(&mut decoder, &[], &mut events);
    assert!(events.is_empty());
    assert!(rtklib2::rtcm3::Rtcm3Reader::new().next_frame().is_none());

    let header = rtklib2::timetag::TagHeader::new(
        "example".into(),
        0,
        rtklib2::time::Time::from_parts(0, 0.0)?,
    );
    let encoded = rtklib2::timetag::encode_header(&header);
    assert_eq!(rtklib2::timetag::decode_header(&encoded)?, header);
    Ok(())
}

#[test]
fn ntrip_messages_and_connections() -> Result<(), rtklib2::FormatsError> {
    let settings = rtklib2::stream::ntrip::NtripSettings::new("example.invalid", "MOUNT");
    let request = rtklib2::ntrip::client_request(
        &settings.mountpoint,
        &settings.user,
        &settings.password,
        &settings.agent,
        None,
    )?;
    assert!(request.starts_with(b"GET /MOUNT HTTP/1.0\r\n"));
    Ok(())
}

#[test]
fn stream_transports_share_interface() {
    fn byte_stream<T: rtklib2::stream::stream::ByteStream>() {}

    byte_stream::<rtklib2::stream::file::FileStream>();
    byte_stream::<rtklib2::stream::tcp::TcpClientStream>();
    byte_stream::<rtklib2::stream::udp::UdpClientStream>();
}

#[test]
fn stream_setup_and_session() -> Result<(), rtklib2::StreamError> {
    let (path, _) = rtklib2::stream::path::parse_stream(
        "serial://example:9600:8:n:1",
        rtklib2::stream::path::Direction::Input,
    )?;
    let rtklib2::stream::path::StreamPath::Serial { settings, .. } = path else {
        panic!("serial path expected");
    };
    assert_eq!(settings.parity, rtklib2::stream::serial::Parity::None);

    let input = rtklib2::stream::server::StreamSpec::new(rtklib2::stream::path::StreamPath::Stdio);
    let output = input.clone();
    let config = rtklib2::stream::server::ServerConfig::new(input, vec![output]);
    let clock: rtklib2::stream::clock::Clock = config.options.clock.clone();
    assert_eq!(clock, config.options.clock);
    config.check()?;

    let mut session =
        rtklib2::stream::session::UbxSppSession::new(rtklib2::spp::SppOptions::default());
    let mut events = Vec::new();
    session.push_bytes(&[], &mut events);
    assert!(events.is_empty());
    let stopped: Option<rtklib2::ephemeris::LiveNavigationError> = session.stopped();
    let same_type: Option<rtklib2::stream::session::LiveNavigationError> = stopped;
    assert_eq!(same_type, None);
    let live = rtklib2::ephemeris::LiveNavigation::new();
    assert!(live.navigation().ephemerides().is_empty());
    Ok(())
}

#[test]
fn commands_and_memory_output() -> Result<(), rtklib2::StreamError> {
    let commands = rtklib2::stream::command::parse_command_file("PING\n")?;
    assert_eq!(
        commands.start,
        [rtklib2::stream::command::Command::Text("PING".into())]
    );
    let mut output = rtklib2::stream::stdio::StdoutStream::from_writer(Vec::<u8>::new());
    let report = rtklib2::stream::command::send_commands(&mut output, &commands.start);
    assert!(report.error.is_none());
    assert_eq!(report.bytes_written, b"PING\r\n".len() as u64);
    assert_eq!(output.read(&mut [])?, 0);
    Ok(())
}

#[test]
fn stream_error_identity() {
    let error: rtklib2::stream::Error = rtklib2::StreamError::OutputCount(0);
    let error: rtklib2::StreamError = error;
    assert!(matches!(error, rtklib2::stream::Error::OutputCount(0)));
}

#[test]
fn live_state_requests_follow_enabled_selected_ranges() {
    use rtklib2::obs::{CodeSelection, ObsEpoch, SatObs, SignalObs};
    use rtklib2::sat::{Satellite, System};
    use rtklib2::signal::Code;
    use rtklib2::spp::{Spp, SppOptions};
    let satellite = |id: &str| id.parse::<Satellite>().unwrap();
    let observation = |id: &str, code, slot, range| SatObs {
        satellite: satellite(id),
        signals: vec![SignalObs {
            code,
            source_slot: Some(slot),
            pseudorange: range,
            phase: None,
            doppler: None,
            snr: None,
            lli: 0,
        }],
    };
    let mut epoch = ObsEpoch {
        time: rtklib2::time::Time::from_parts(0, 0.0).unwrap(),
        satellites: vec![
            observation("E01", Code::L1C, 0, Some(2.0e7)),
            observation("G03", Code::L2W, 1, Some(2.0e7)),
            observation("G02", Code::L1C, 0, None),
            observation("G01", Code::L1C, 0, Some(2.0e7)),
            observation(
                "G04",
                Code::L1C,
                CodeSelection::FREQUENCY_INDEXES,
                Some(2.0e7),
            ),
        ],
        code_selection: Some(CodeSelection::decoder_slots()),
    };
    let mut options = SppOptions::default();
    options.systems = vec![System::Gps];
    let mut spp = Spp::new(options);
    assert_eq!(
        spp.state_satellites(&epoch).collect::<Vec<_>>(),
        [satellite("G03"), satellite("G01")]
    );
    let mut selection = CodeSelection::default();
    selection.select(System::Gps, &[Code::L2W]);
    epoch.code_selection = Some(selection);
    assert_eq!(
        spp.state_satellites(&epoch).collect::<Vec<_>>(),
        [satellite("G03")]
    );
    epoch.code_selection = Some(CodeSelection::default());
    assert_eq!(spp.state_satellites(&epoch).count(), 0);
    let nav = rtklib2::ephemeris::Navigation::new(Vec::new(), None);
    assert_eq!(
        spp.solve(&epoch, &nav),
        Err(rtklib2::CoreError::TooFewSatellites { used: 0 })
    );
    epoch.satellites.truncate(1);
    assert_eq!(
        spp.solve(&epoch, &nav),
        Err(rtklib2::CoreError::NoObservations)
    );
}
