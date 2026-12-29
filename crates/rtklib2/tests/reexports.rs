//! These tests use public API paths through one library dependency.
//! They use deterministic calls and transport type checks.

use rtklib2::stream::stream::ByteStream;

// Input bits cover signed zero, NaN payload and negative infinity.
const RAW_POSITION_BITS: [u64; 3] = [
    0x8000_0000_0000_0000,
    0x7ff8_1234_5678_9abc,
    0xfff0_0000_0000_0000,
];

#[test]
fn calendar_fields_and_gga_signatures() -> Result<(), rtklib2::CoreError> {
    use rtklib2::nmea::{GgaFix, gga};
    use rtklib2::time::{CalendarFields, Time};

    let _: fn(CalendarFields) -> Result<Time, rtklib2::CoreError> = Time::from_calendar;
    let _: fn(Time) -> CalendarFields = Time::to_calendar;
    let _: fn(Time, usize) -> CalendarFields = Time::to_calendar_for_text;
    let _: fn(CalendarFields, f64, f64, f64, u8, usize) -> GgaFix = GgaFix::new;
    // Binary 59.995 is below decimal tie: time text keeps 59.99.
    // NMEA margin carries.
    let utc = CalendarFields::try_new(2000, 2, 29, 12, 59, 59.995)?;
    let time = Time::from_calendar(utc)?;
    assert_eq!(time.format(2), "2000/02/29 12:59:59.99");
    let fix = GgaFix::new(time.to_calendar(), 35.5, 139.25, 10.0, 1, 7);
    let fields: CalendarFields = fix.utc;
    assert_eq!(fields.into_array(), [2000.0, 2.0, 29.0, 12.0, 59.0, 59.995]);
    assert!(gga(&fix).starts_with("$GPGGA,130000.00,"));
    Ok(())
}

#[test]
fn gga_calendar_keeps_raw_bits() {
    use rtklib2::nmea::GgaFix;
    use rtklib2::time::CalendarFields;

    let bits = [
        0x8000_0000_0000_0000,
        0x7ff8_1234_5678_9abc,
        0xfff0_0000_0000_0000,
        0x7ff0_0000_0000_0000,
        (-0.25_f64).to_bits(),
        60.0_f64.to_bits(),
    ];
    let mut fix = GgaFix::new(
        CalendarFields::from_raw(bits.map(f64::from_bits)),
        0.0,
        0.0,
        0.0,
        0,
        0,
    );
    assert_eq!(fix.utc.as_array().map(f64::to_bits), bits);
    fix.utc = CalendarFields::from_raw(bits.map(f64::from_bits));
    assert_eq!(fix.utc.into_array().map(f64::to_bits), bits);
}

#[test]
fn coordinate_types_and_functions() -> Result<(), rtklib2::CoreError> {
    use rtklib2::atmos::{
        Klobuchar, ionospheric_mapping, klobuchar_delay, niell_mapping, saastamoinen_delay,
    };
    use rtklib2::coord::{
        EcefPosition, EcefVector, EnuVector, Geodetic, covariance_to_ecef, covariance_to_enu,
        ecef_to_enu, ecef_to_geodetic, enu_rotation, geodetic_to_ecef,
    };
    use rtklib2::geometry::{azimuth_elevation, geometric_distance};
    use rtklib2::time::Time;

    let _: fn(&EcefPosition) -> Geodetic = ecef_to_geodetic;
    let _: fn(&Geodetic) -> EcefPosition = geodetic_to_ecef;
    let _: fn(&Geodetic) -> [[f64; 3]; 3] = enu_rotation;
    type Covariance = [[f64; 3]; 3];
    let _: fn(&Geodetic, &Covariance) -> Covariance = covariance_to_enu;
    let _: fn(&Geodetic, &Covariance) -> Covariance = covariance_to_ecef;
    let _: fn(&Geodetic, &EcefVector) -> EnuVector = ecef_to_enu;
    let _: fn(&EcefPosition, &EcefPosition) -> Option<(f64, EcefVector)> = geometric_distance;
    let _: fn(&Geodetic, &EcefVector) -> (f64, f64) = azimuth_elevation;
    let _: fn(Time, Option<&Klobuchar>, &Geodetic, f64, f64) -> f64 = klobuchar_delay;
    let _: fn(&Geodetic, f64, f64) -> f64 = saastamoinen_delay;
    let _: fn(Time, &Geodetic, f64) -> (f64, f64) = niell_mapping;
    let _: fn(&Geodetic, f64) -> f64 = ionospheric_mapping;

    // Exact local axes at zero latitude and longitude.
    let pos = Geodetic::try_new(0.0, 0.0, -5.0)?;
    let receiver = geodetic_to_ecef(&pos);
    let converted = ecef_to_geodetic(&receiver);
    let vector = EcefVector::try_from([1.0, 2.0, 3.0])?;
    let local: EnuVector = ecef_to_enu(&converted, &vector);
    assert_eq!(local.into_array(), [2.0, 3.0, 1.0]);
    assert_eq!(
        Geodetic::try_new(core::f64::consts::PI, 0.0, 0.0),
        Err(rtklib2::CoreError::InvalidCoordinate)
    );
    Ok(())
}

#[test]
fn nmea_position_keeps_raw_bits() {
    use rtklib2::coord::EcefPosition;
    use rtklib2::stream::server::NmeaRequest;

    let request = NmeaRequest {
        position_ecef: EcefPosition::from_raw(RAW_POSITION_BITS.map(f64::from_bits)),
        cycle: core::time::Duration::ZERO,
    };
    let position: EcefPosition = request.position_ecef;
    assert_eq!(position.into_array().map(f64::to_bits), RAW_POSITION_BITS);

    let input = rtklib2::stream::server::StreamSpec::new(rtklib2::stream::path::StreamPath::Stdio);
    let mut config = rtklib2::stream::server::ServerConfig::new(input.clone(), vec![input]);
    config.nmea = Some(request);
    config.check().unwrap();
    assert_eq!(
        config
            .nmea
            .unwrap()
            .position_ecef
            .into_array()
            .map(f64::to_bits),
        RAW_POSITION_BITS
    );
}

#[test]
fn satellite_output_positions_keep_raw_bits() -> Result<(), rtklib2::CoreError> {
    use rtklib2::coord::EcefPosition;
    use rtklib2::ephemeris::{GroupDelay, SatPosition, SatState};

    let position = EcefPosition::from_raw(RAW_POSITION_BITS.map(f64::from_bits));
    let output = SatPosition {
        position,
        clock_bias: 0.0,
        variance: 0.0,
    };
    let output_position: EcefPosition = output.position;
    assert_eq!(
        output_position.into_array().map(f64::to_bits),
        RAW_POSITION_BITS
    );
    let state = SatState {
        transmit_time: rtklib2::time::Time::from_parts(0, 0.0)?,
        position: output_position,
        velocity: [0.0; 3],
        clock_bias: 0.0,
        clock_drift: 0.0,
        variance: 0.0,
        health: 0,
        group_delay: GroupDelay::Tgd(0.0),
    };
    let state_position: EcefPosition = state.position;
    assert_eq!(
        state_position.into_array().map(f64::to_bits),
        RAW_POSITION_BITS
    );
    Ok(())
}

#[test]
fn broadcast_positions_keep_raw_bits() -> Result<(), rtklib2::CoreError> {
    use rtklib2::coord::EcefPosition;
    use rtklib2::ephemeris::{GlonassEphemeris, SbasEphemeris};
    use rtklib2::sat::{Satellite, System};

    let position = EcefPosition::from_raw(RAW_POSITION_BITS.map(f64::from_bits));
    let epoch = rtklib2::time::Time::from_parts(0, 0.0)?;
    let glonass = GlonassEphemeris {
        satellite: Satellite::new(System::Glonass, 1)?,
        iode: 0,
        channel: 0,
        svh: 0,
        sva: None,
        age: 0,
        flags: None,
        toe: epoch,
        tof: epoch,
        position,
        velocity: [0.0; 3],
        acceleration: [0.0; 3],
        taun: 0.0,
        gamn: 0.0,
        dtaun: None,
    };
    let glonass_position: EcefPosition = glonass.position;
    assert_eq!(
        glonass_position.into_array().map(f64::to_bits),
        RAW_POSITION_BITS
    );
    let sbas = SbasEphemeris {
        satellite: Satellite::new(System::Sbas, 120)?,
        t0: epoch,
        tof: epoch,
        sva: 0,
        svh: 0,
        position,
        velocity: [0.0; 3],
        acceleration: [0.0; 3],
        af0: 0.0,
        af1: 0.0,
    };
    let sbas_position: EcefPosition = sbas.position;
    assert_eq!(
        sbas_position.into_array().map(f64::to_bits),
        RAW_POSITION_BITS
    );
    Ok(())
}

#[test]
fn header_and_station_positions_keep_raw_bits() -> Result<(), rtklib2::CoreError> {
    use rtklib2::convert::options::HeaderFields;
    use rtklib2::coord::EcefPosition;
    use rtklib2::rinex::{ObsHeader, ObsTypes};
    use rtklib2::rtcm3::StationInfo;

    let position = EcefPosition::from_raw(RAW_POSITION_BITS.map(f64::from_bits));
    let mut fields = HeaderFields::default();
    assert_eq!(fields.approx_position, None);
    fields.approx_position = Some(position);
    let fields_position: Option<EcefPosition> = fields.approx_position;
    let fields_position = fields_position.expect("assigned position");
    let epoch = rtklib2::time::Time::from_parts(0, 0.0)?;
    let mut header = ObsHeader::new(211, ObsTypes::new(), epoch, epoch);
    assert_eq!(
        header.approx_position.into_array().map(f64::to_bits),
        [0; 3]
    );
    header.approx_position = fields_position;
    let header_position: EcefPosition = header.approx_position;
    let mut station = StationInfo::default();
    assert_eq!(station.position.into_array().map(f64::to_bits), [0; 3]);
    station.position = header_position;
    let station_position: EcefPosition = station.position;
    for position in [fields_position, header_position, station_position] {
        assert_eq!(position.into_array().map(f64::to_bits), RAW_POSITION_BITS);
    }
    Ok(())
}

#[test]
fn rtk_position_types_are_public() -> Result<(), rtklib2::CoreError> {
    use rtklib2::coord::EcefPosition;
    use rtklib2::ephemeris::Navigation;
    use rtklib2::obs::ObsEpoch;
    use rtklib2::rtk::{Rtk, RtkOptions};

    let mut rtk = Rtk::new(RtkOptions::default())?;
    let mut states = rtk.states();
    let position: Option<EcefPosition> = states.position;
    assert!(position.is_none());
    states.position = Some(EcefPosition::from_raw(
        RAW_POSITION_BITS.map(f64::from_bits),
    ));
    assert_eq!(
        states
            .position
            .expect("assigned position")
            .into_array()
            .map(f64::to_bits),
        RAW_POSITION_BITS
    );
    let epoch = ObsEpoch {
        time: rtklib2::time::Time::from_parts(0, 0.0)?,
        satellites: Vec::new(),
        code_selection: None,
    };
    let navigation = Navigation::new(Vec::new(), None);
    let base_position = EcefPosition::from_raw([0.0; 3]);
    assert_eq!(
        rtk.solve(&epoch, &epoch, &base_position, &navigation),
        Err(rtklib2::CoreError::NoObservations)
    );
    Ok(())
}

#[test]
fn solution_position_keeps_raw_bits() -> Result<(), rtklib2::CoreError> {
    use rtklib2::coord::EcefPosition;
    use rtklib2::spp::{Solution, SolutionStatus};

    let solution = Solution {
        time: rtklib2::time::Time::from_parts(0, 0.0)?,
        position: EcefPosition::from_raw(RAW_POSITION_BITS.map(f64::from_bits)),
        covariance: [[0.0; 3]; 3],
        clock_bias: 0.0,
        time_offsets: Vec::new(),
        status: SolutionStatus::Single,
        satellites: 0,
        age: None,
        ratio: None,
        raim_excluded: None,
        velocity: None,
    };
    let position: EcefPosition = solution.position;
    assert_eq!(position.into_array().map(f64::to_bits), RAW_POSITION_BITS);
    Ok(())
}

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
    assert!(rtklib2::nmea::rmc_empty().starts_with("$GPRMC,"));
    let _: fn() -> rtklib2::nmea::RmcWriter = rtklib2::nmea::RmcWriter::new;
    let _: fn(&rtklib2::spp::Solution) -> String = rtklib2::nmea::gst;
    let satellites: [rtklib2::nmea::NmeaSatellite; 0] = [];
    assert_eq!(rtklib2::nmea::gsa(false, &satellites), "");
    assert_eq!(rtklib2::nmea::gsv(&satellites), "");
    assert_ne!(rtklib2::pos::PosForm::Nmea, rtklib2::pos::PosForm::Geodetic);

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
            ..SignalObs::new(code)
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
    assert_eq!(options.ionosphere, rtklib2::spp::SppIonosphere::Broadcast);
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

#[test]
fn option_files() -> Result<(), rtklib2::FormatsError> {
    use rtklib2::options::{OptionSet, OptionValue, UnsupportedOption, read_options};

    let (mut set, notes) = read_options(&b"pos1-elmask =10\n"[..])?;
    assert!(notes.is_empty());
    assert_eq!(set.get("pos1-elmask"), Some(&OptionValue::Number(10.0)));
    set.set("pos1-elmask", "15")?;
    assert_eq!(set, OptionSet::default());
    set.set("pos1-posmode", "movingbase")?;
    let (options, unsupported): (rtklib2::post::PostOptions, Vec<UnsupportedOption>) =
        set.post_options();
    assert_eq!(options.direction, rtklib2::post::Direction::Forward);
    assert_eq!(unsupported[0].to_string(), "pos1-posmode=movingbase");
    let mut file = Vec::new();
    set.write(&mut file, "")?;
    assert_eq!(read_options(&file[..])?.0, set);
    Ok(())
}

#[test]
fn antenna_types_and_readers() -> Result<(), rtklib2::FormatsError> {
    use rtklib2::antenna::{PhaseCenter, ReceiverAntenna, VARIATION_STEP_DEG, VARIATION_VALUES};
    use rtklib2::antex::{
        AntennaFile, AntennaMatch, AntennaNote, AntennaNoteKind, AntennaSetup, CalibratedAntenna,
        read_antenna_file, read_antex, read_ngs, set_up_antenna,
    };
    use rtklib2::coord::EnuVector;
    use rtklib2::rinex::ObsStation;

    let _: fn(&ReceiverAntenna, f64, f64, bool) -> [f64; 4] = ReceiverAntenna::range_corrections;
    let _: fn(&'static str) -> Result<AntennaFile, rtklib2::FormatsError> =
        read_antenna_file::<&str>;
    let _: Option<(PhaseCenter, AntennaNote, AntennaNoteKind, CalibratedAntenna)> = None;
    let _: fn(&str, EnuVector, &ObsStation, &AntennaFile) -> AntennaSetup = set_up_antenna;
    assert_eq!(AntennaFile::default().find("A"), None::<(_, AntennaMatch)>);
    assert_eq!(VARIATION_VALUES, 19);
    assert_eq!(VARIATION_STEP_DEG, 5.0);
    for read in [read_antex::<&[u8]>, read_ngs::<&[u8]>] {
        assert_eq!(read(b"")?, AntennaFile::default());
    }
    assert_eq!(
        ReceiverAntenna::default().range_corrections(0.0, 1.0, true),
        [0.0; 4]
    );
    Ok(())
}

#[test]
fn station_of_an_observation_file() {
    use rtklib2::rinex::{ObsStation, RinexObs};

    let _: fn(&RinexObs) -> &ObsStation = |obs| &obs.station;
    let _ = rtklib2::station::find_station::<&[u8]>;
    let station = ObsStation::default();
    assert!(station.antenna_type.is_empty());
    assert_eq!(station.antenna_delta.into_array(), [0.0; 3]);
}

#[test]
fn reading_with_options_and_joining() {
    use rtklib2::obs::TimeMark;
    use rtklib2::rinex::{ObsReadOptions, RinexObs, join_obs, read_obs_with};

    let read = read_obs_with(&[][..], &ObsReadOptions::default());
    let _: Result<RinexObs, rtklib2::FormatsError> = read;
    let _: fn(&RinexObs) -> &[TimeMark] = |obs| &obs.marks;
    let joined = join_obs(Vec::new());
    assert!(joined.epochs.is_empty() && joined.marks.is_empty());
}

#[test]
fn post_processing_types_and_function() -> Result<(), rtklib2::CoreError> {
    use rtklib2::ephemeris::Navigation;
    use rtklib2::post::{
        Direction, MarkSolution, PostInput, PostMethod, PostOptions, PostPass, PostSolution,
        PostStep, process,
    };

    let _: Option<(Direction, PostMethod, PostPass, PostStep<'static>)> = None;
    let _: fn(&PostSolution) -> &[MarkSolution] = |solution| &solution.marks;
    let navigation = Navigation::new(Vec::new(), None);
    let options = PostOptions::single(rtklib2::spp::SppOptions::default());
    let result: PostSolution =
        process(&PostInput::single(&[], &navigation), &options, &mut |_| {
            core::ops::ControlFlow::Continue(())
        })?;
    assert!(result.solutions.is_empty() && !result.stopped);
    Ok(())
}

#[test]
fn status_writer() {
    use rtklib2::status::{StatusLevel, StatusWriter};

    let writer = StatusWriter::new(Vec::new(), StatusLevel::Residual);
    assert!(writer.into_inner().is_empty());
}

#[test]
fn post_processing_over_files() -> std::io::Result<()> {
    use rtklib2::stream::post_files::{PostFiles, PostOutput, PostSpan, run_to_writer};
    let _ = run_to_writer;
    assert!(PostFiles::default().rover.is_empty());
    assert!(PostSpan::default().start.is_none() && PostOutput::default().header);
    assert_eq!(rtklib2::rinex::read_file_type(&b""[..])?, None);
    Ok(())
}

#[test]
fn geoid_height_signature() {
    use rtklib2::coord::Geodetic;

    let _: fn(&Geodetic) -> f64 = rtklib2::geoid::geoid_height;
}

#[test]
fn earth_rotation_and_tide_values() {
    use rtklib2::coord::{EcefPosition, EcefVector};
    use rtklib2::earth::{EarthOrientation, EarthOrientationRecord, EarthOrientationTable};
    use rtklib2::earth::{EciToEcef, SunMoon, eci_to_ecef, gmst, sun_moon_positions};
    use rtklib2::rtk::RtkOptions;
    use rtklib2::stream::product_files::{ProductError, read_earth_orientation};
    use rtklib2::tides::{CONSTITUENTS, OceanLoading, TideOptions};
    use rtklib2::time::Time;

    let _: fn(&TideOptions, Time, EcefPosition, Option<&OceanLoading>) -> EcefVector =
        TideOptions::displacement;
    let options = RtkOptions::default();
    let _: (&TideOptions, &Option<OceanLoading>, &Option<OceanLoading>) = (
        &options.tides,
        &options.ocean_loading_rover,
        &options.ocean_loading_base,
    );
    let _ = |path: &str| -> Result<usize, ProductError> {
        Ok(read_earth_orientation(path, None)?.paths.len())
    };

    let _: fn(Time, f64) -> f64 = gmst;
    let _: fn(Time, &EarthOrientation) -> EciToEcef = eci_to_ecef;
    let _: fn(Time, &EarthOrientation) -> SunMoon = sun_moon_positions;
    let _: fn(&EarthOrientationTable, Time) -> Option<EarthOrientation> = EarthOrientationTable::at;
    let records: Result<Vec<EarthOrientationRecord>, rtklib2::FormatsError> =
        rtklib2::erp::read_erp(&b""[..]);
    assert!(records.is_ok_and(|records| records.is_empty()));
    let loading: Result<Option<OceanLoading>, rtklib2::FormatsError> =
        rtklib2::blq::find_ocean_loading(&b""[..], "A");
    assert!(matches!(loading, Ok(None)));
    assert_eq!(CONSTITUENTS, 11);
    assert_eq!(rtklib2::consts::AU, 149_597_870_691.0);
    assert_eq!(rtklib2::consts::AS2R, std::f64::consts::PI / 648_000.0);
}

#[test]
fn precise_orbits_and_clocks() {
    use rtklib2::ephemeris::{EphemerisSource, Navigation};
    use rtklib2::precise::{ClockEpoch, OrbitEpoch, PreciseProducts};

    let orbits: Result<Vec<OrbitEpoch>, rtklib2::FormatsError> = rtklib2::sp3::read_sp3(&b""[..]);
    assert!(orbits.is_ok_and(|epochs| epochs.is_empty()));
    let clocks: Result<Vec<ClockEpoch>, rtklib2::FormatsError> =
        rtklib2::rinex::read_clock(&b""[..]);
    assert!(clocks.is_err()); // a file without a header
    let mut nav = Navigation::new(Vec::new(), None);
    nav.set_precise(Some(PreciseProducts::default()));
    assert!(nav.precise().is_some());
    let options = rtklib2::spp::SppOptions::default();
    assert_eq!(options.ephemeris, EphemerisSource::Broadcast);
}

#[test]
fn satellite_antennas_and_phase_windup() {
    use rtklib2::antex::{SatelliteAntennaEntry, read_antex};
    use rtklib2::attitude::phase_windup;
    use rtklib2::coord::EcefPosition;
    use rtklib2::precise::SatelliteAntenna;
    use rtklib2::time::Time;

    let file = read_antex(&b""[..]);
    let entries: Vec<SatelliteAntennaEntry> = file.map(|f| f.satellites).unwrap_or_default();
    assert!(entries.is_empty());
    let antenna = SatelliteAntenna::default();
    let origin = EcefPosition::try_new(0.0, 0.0, 0.0).expect("a position");
    assert_eq!(antenna.range_corrections(origin, origin), [0.0; 4]);
    let time = Time::from_gps_week(2442, 0.0).expect("a time");
    assert_eq!(phase_windup(time, origin, [0.0; 3], origin, 0.0), None);
}

#[test]
fn state_space_corrections() {
    use rtklib2::corrections::{CorrectionPart, Corrections, RangeAccuracy, Validity};
    use rtklib2::raw::RawEvent;
    use rtklib2::rtcm3::{Rtcm3Output, SsrMessage};
    use rtklib2::sat::{Satellite, System};
    use rtklib2::time::Time;

    let time = Time::from_gps_week(2442, 0.0).expect("a time");
    let satellite = Satellite::new(System::Gps, 1).expect("a satellite");
    let accuracy = RangeAccuracy::new(Validity::new(time, 5.0, 0), 0);
    let mut store = Corrections::default();
    store.apply(satellite, CorrectionPart::Accuracy(accuracy));
    assert_eq!(store.satellites().len(), 1);
    let event: fn(SsrMessage) -> RawEvent = RawEvent::Corrections;
    let output: fn(SsrMessage) -> Rtcm3Output = Rtcm3Output::Corrections;

    let mut nav = rtklib2::ephemeris::Navigation::new(Vec::new(), None);
    nav.set_corrections(Some(store.clone()));
    assert_eq!(nav.corrections(), Some(&store));
    assert_eq!(nav.corrections_mut(), &store);
    for source in [
        rtklib2::ephemeris::EphemerisSource::CorrectedAntenna,
        rtklib2::ephemeris::EphemerisSource::CorrectedMass,
    ] {
        assert!(
            nav.satellite_state_from(source, satellite, time, time, 2.2e7)
                .is_none()
        );
    }
    let _ = (event, output);
}
