use std::collections::{BTreeMap, VecDeque};
use std::io::{ErrorKind, Write};
use std::net::TcpListener;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use rtklib2_formats::nmea::gga;
use rtklib2_formats::ubx::Message;
use rtklib2_formats::ubx::nav::{
    CarrierSolution, FixType, NavDop, NavPvt, Position, UtcDate, UtcTime,
};

use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_stream::ntrip::NtripSettings;

use super::*;
use crate::common::{read_bytes, read_rtcm3_frames};
use crate::live_spp::tests::{live, pvt};
use crate::message::Latest;
use crate::session::{
    ByteLink, Command, Event, EventSink, Flow, PortCorrections, Session, SessionHandle,
};
use loopback::{accept_before, read_request, read_until, repeat_connect};

/// The bounded peers of the loopback tests of `rtklib2-stream`.
#[allow(dead_code, reason = "this file uses only some of the helpers")]
#[path = "../../../rtklib2-stream/tests/loopback/mod.rs"]
pub(crate) mod loopback;

/// A NAV-PVT of 2026-10-27, a Tuesday, with a position. The UTC time is 12:00:00 less a
/// quarter of a second, so GPST is 18 s more: 12:00:17.75, which is 216,017.75 s of its
/// week.
pub(crate) fn noon_pvt() -> NavPvt {
    let mut pvt = pvt(216_017_750, true, None);
    pvt.utc_date = Some(UtcDate {
        year: 2026,
        month: 10,
        day: 27,
    });
    pvt.utc_time = Some(UtcTime {
        hour: 12,
        minute: 0,
        second: 0,
        fraction_s: -0.25,
    });
    pvt.fix_type = FixType::Fix3D;
    pvt.carrier_solution = CarrierSolution::Fixed;
    pvt.num_sv = 12;
    pvt.position = Some(Position {
        lon_deg: -120.25,
        lat_deg: 35.5,
        height_m: 560.5,
        hmsl_m: 514.0,
    });
    pvt
}

/// Live data of this NAV-PVT and of a NAV-DOP with HDOP 0.8, both arrived at `at`.
fn with_dop(pvt: NavPvt, at: Instant) -> LiveData {
    // UBX-22008968 R01, 3.15.3: a NAV-DOP payload has 18 bytes.
    let mut dop = NavDop::from_payload(&[0u8; 18]).expect("18 zero bytes decode");
    dop.hdop = 0.8;
    let mut data = live(pvt, at);
    data.dop = Some(Latest { value: dop, at });
    data
}

// The sentence and its check sum are worked by hand (NMEA 0183: the XOR of the
// characters between `$` and `*`). The height above the geoid is 514.000 m and the
// separation 560.5 - 514.0.
#[test]
fn the_sentence_takes_the_time_of_the_epoch_and_the_place_of_the_antenna() {
    let at = Instant::now();
    let fix = gga_fix(&with_dop(noon_pvt(), at), at).expect("a fix");
    assert_eq!(
        gga(&fix),
        "$GPGGA,115959.75,3530.0000000,N,12015.0000000,W,4,12,0.8,514.000,M,46.500,M,0.0,0000*59\r\n"
    );
}

// Quality of NMEA 0183: 4 fixed, 5 float, 2 differential, 1 single.
#[test]
fn the_quality_is_that_of_the_solution() {
    let at = Instant::now();
    for (carrier, diff, quality) in [
        (CarrierSolution::Fixed, true, 4),
        (CarrierSolution::Float, true, 5),
        (CarrierSolution::None, true, 2),
        (CarrierSolution::None, false, 1),
    ] {
        let mut pvt = noon_pvt();
        pvt.carrier_solution = carrier;
        pvt.diff_soln = diff;
        let fix = gga_fix(&live(pvt, at), at).expect("a fix");
        assert_eq!(fix.quality, quality, "{carrier:?} {diff}");
    }
}

#[test]
fn no_sentence_without_position_time_or_a_fix_of_the_antenna() {
    let at = Instant::now();
    let changes: [fn(&mut NavPvt); 5] = [
        |pvt| pvt.position = None,
        |pvt| pvt.utc_time = None,
        |pvt| pvt.utc_date = None,
        |pvt| pvt.gnss_fix_ok = false,
        |pvt| pvt.fix_type = FixType::TimeOnly,
    ];
    for (i, change) in changes.into_iter().enumerate() {
        let mut pvt = noon_pvt();
        change(&mut pvt);
        assert_eq!(gga_fix(&live(pvt, at), at), None, "{i}");
    }
    assert_eq!(gga_fix(&LiveData::default(), at), None);
}

// A NAV-DOP older than 3 s is not used.
#[test]
fn a_stale_dop_gives_no_hdop() {
    let at = Instant::now();
    let data = with_dop(noon_pvt(), at);
    let late = at + Duration::from_millis(3_001);
    assert_eq!(gga_fix(&data, late).expect("a fix").hdop, None);
}

#[test]
fn the_timer_sends_each_ten_seconds_while_the_fix_is_fresh() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let fix = gga_fix(&live(noon_pvt(), start), start).expect("a fix");
    let mut timer = GgaTimer::default();
    timer.set_on(true);
    assert!(timer.take_due(at(0)).is_none(), "no fix yet");
    timer.set_fix(fix.clone(), at(0));
    assert_eq!(timer.take_due(at(0)), Some(&fix), "at once with a fix");
    timer.set_fix(fix.clone(), at(9_000));
    assert!(timer.take_due(at(9_900)).is_none());
    assert!(timer.take_due(at(10_000)).is_some());
    // The fix of 9 s is more than 3 s old at 20 s.
    assert!(timer.take_due(at(20_000)).is_none());
    timer.set_fix(fix.clone(), at(25_000));
    assert!(timer.take_due(at(25_000)).is_some(), "at once again");
    // A fix that is exactly 3 s old still goes.
    timer.set_fix(fix.clone(), at(32_000));
    assert!(timer.take_due(at(35_000)).is_some());
    timer.set_fix(fix.clone(), at(46_000));
    timer.set_on(false);
    assert!(timer.take_due(at(46_000)).is_none());
    timer.set_on(true);
    timer.set_fix(fix, at(47_000));
    assert!(timer.take_due(at(50_001)).is_none(), "older than 3 s");
}

/// A fake caster: a list of read results and the bytes written to it.
#[derive(Default)]
struct FakeCaster {
    reads: VecDeque<Result<Vec<u8>, ErrorKind>>,
    written: Arc<Mutex<Vec<u8>>>,
    /// Counts the calls of `read`.
    read_calls: Arc<Mutex<u32>>,
}

impl ByteLink for FakeCaster {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        *self.read_calls.lock().unwrap() += 1;
        match self.reads.pop_front() {
            Some(Ok(bytes)) => {
                buffer[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
            Some(Err(kind)) => Err(Error::Io(std::io::Error::from(kind))),
            None => Ok(0),
        }
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.written.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }
}

/// A session over a fake caster that gives `pieces`, with its two channels.
struct Rig {
    session: CasterSession<FakeCaster>,
    commands: Sender<CasterCommand>,
    events: Receiver<CasterEvent>,
}

fn rig_over(link: FakeCaster, slots: usize) -> Rig {
    rig_at(link, slots, None)
}

/// A rig whose session knows the time `time`.
fn rig_at(link: FakeCaster, slots: usize, time: Option<Time>) -> Rig {
    let (commands, command_receiver) = mpsc::channel();
    let (event_sender, events) = mpsc::sync_channel(slots);
    let session = CasterSession::new(link, command_receiver, event_sender, Box::new(|| {}), time);
    Rig {
        session,
        commands,
        events,
    }
}

fn rig(pieces: Vec<Vec<u8>>, slots: usize) -> Rig {
    let link = FakeCaster {
        reads: pieces.into_iter().map(Ok).collect(),
        ..FakeCaster::default()
    };
    rig_over(link, slots)
}

/// Adds all data that waits in the channel to `total`.
fn take_data(events: &Receiver<CasterEvent>, total: &mut CasterData) {
    while let Ok(event) = events.try_recv() {
        if let CasterEvent::Data(data) = event {
            total.join(*data);
        }
    }
}

/// Steps once for each piece at `start` and gives all data.
fn run_all(rig: &mut Rig, steps: usize, start: Instant) -> CasterData {
    let mut total = CasterData::default();
    for _ in 0..steps {
        assert_eq!(rig.session.step(start), CasterFlow::Continue);
        take_data(&rig.events, &mut total);
    }
    total
}

/// The number of messages of each number.
fn numbers(data: &CasterData) -> BTreeMap<u16, u64> {
    let mut numbers = BTreeMap::new();
    for &(_, number) in &data.messages {
        *numbers.entry(number).or_insert(0) += 1;
    }
    for (&number, older) in &data.older {
        *numbers.entry(number).or_insert(0) += older.count;
    }
    numbers
}

/// The corrections that reached the port thread.
fn handed_over(port: &Receiver<Command>) -> Vec<Corrections> {
    std::iter::from_fn(|| port.try_recv().ok())
        .map(|command| match command {
            Command::Corrections(corrections) => corrections,
            other => panic!("unexpected {other:?}"),
        })
        .collect()
}

// The stored list of the messages of the file (number, bytes of header and payload) and
// the counts of the reader of RTKLIB-EX on it: 429 messages of 57,873 bytes with their
// check sums, 58 other bytes, no bad check sum.
#[test]
fn a_stored_stream_gives_its_messages_in_pieces_of_any_size() {
    let bytes = read_bytes("rtcm/testglo.rtcm3");
    let list: Vec<(u16, usize)> =
        String::from_utf8(read_bytes("reference/testglo_rtcm3_frames.txt"))
            .expect("text")
            .lines()
            .map(|line| {
                let (number, length) = line.split_once(' ').expect("two fields");
                (number.parse().unwrap(), length.parse().unwrap())
            })
            .collect();
    for piece in [1, 700, 4096] {
        let pieces: Vec<Vec<u8>> = bytes.chunks(piece).map(<[u8]>::to_vec).collect();
        let steps = pieces.len();
        let mut rig = rig(pieces, 8);
        let (port, port_receiver) = mpsc::channel();
        rig.commands.send(CasterCommand::Port(Some(port))).unwrap();
        let data = run_all(&mut rig, steps, Instant::now());

        assert_eq!(
            numbers(&data),
            BTreeMap::from([(1004, 186), (1005, 19), (1012, 186), (1019, 19), (1020, 19)]),
            "{piece}"
        );
        assert_eq!(data.reader.frames, 429);
        assert_eq!(data.reader.bad_crc, 0);
        assert_eq!(data.reader.skipped_bytes, 58);
        assert_eq!(data.bytes, 57_873 + 58);

        let handed = handed_over(&port_receiver);
        assert!(handed.iter().all(|corrections| !corrections.forward));
        let raw: Vec<u8> = handed.iter().flat_map(|c| c.bytes.clone()).collect();
        assert_eq!(raw, bytes, "{piece}");
        let frames: Vec<&Rtcm3Frame> = handed.iter().flat_map(|c| &c.frames).collect();
        // The 3 bytes of the check sum are not in the list.
        assert_eq!(
            frames
                .iter()
                .map(|f| (f.number(), f.to_bytes().len() - 3))
                .collect::<Vec<_>>(),
            list
        );
        assert_eq!(
            frames.iter().map(|f| f.to_bytes().len()).sum::<usize>(),
            57_873
        );
    }
}

/// The station that the newest message of one read left.
fn station_after(rig: &mut Rig) -> Option<StationInfo> {
    assert_eq!(rig.session.step(Instant::now()), CasterFlow::Continue);
    let mut total = CasterData::default();
    take_data(&rig.events, &mut total);
    total.station
}

/// The messages of a stored file, one in each piece.
pub(crate) fn messages_of(name: &str) -> Vec<Vec<u8>> {
    let (frames, _) = read_rtcm3_frames(&read_bytes(name), 4096);
    frames.iter().map(Rtcm3Frame::to_bytes).collect()
}

// Values of the made-up file as its description in `testdata/reference/commands.txt`
// gives them (lengths in 0.1 mm): 1006, 1033 and 1230 of station 4095.
#[test]
fn the_station_messages_give_place_and_texts() {
    let pieces = messages_of("rtcm/station_in_b.rtcm3");
    let steps = pieces.len();
    let mut rig = rig(pieces, 8);
    let data = run_all(&mut rig, steps, Instant::now());
    let station = data.station.expect("a station");
    assert_eq!(station.station_id, Some(4095));
    let [x, y, z] = station.position.into_array();
    assert!((x - 3_404_918.725_9).abs() < 1e-6);
    assert!((y + 4_272_660.64).abs() < 1e-6);
    assert!((z - 3_277_500.0).abs() < 1e-6);
    assert!((station.antenna_height - 1.234_5).abs() < 1e-9);
    assert_eq!(station.receiver_type, "RECEIVER B");
    assert_eq!(
        station.antenna_descriptor,
        "ANTENNA TYPE TEXT OF 31 BYTES.."
    );
    assert_eq!(station.antenna_serial, "A1");
}

// Stations 1, 2 and 1 again at three places; each place is that of the messages 1005,
// whose fields (ECEF, 0.0001 m) were read from the file apart from the decoder.
#[test]
fn a_new_station_is_shown_from_its_first_message() {
    let a = (1, -3_869_297.513_8, 3_436_571.334_5);
    let b = (2, -3_869_296.513_8, 3_436_571.334_5);
    let c = (1, -3_869_297.513_8, 3_436_573.334_5);
    let mut rig = rig(messages_of("rtcm/station_handover.rtcm3"), 8);
    let mut seen = Vec::new();
    for _ in 0..18 {
        if let Some(station) = station_after(&mut rig) {
            let [x, y, _] = station.position.into_array();
            seen.push((station.station_id.unwrap(), x, y));
        }
    }
    let expected = [a, a, b, b, c, c];
    assert_eq!(seen.len(), expected.len());
    for ((id, x, y), (want_id, want_x, want_y)) in seen.into_iter().zip(expected) {
        assert_eq!(id, want_id);
        assert!(
            (x - want_x).abs() < 1e-6 && (y - want_y).abs() < 1e-6,
            "{x} {y}"
        );
    }
}

// The texts of the first station do not stand at the second one.
#[test]
fn a_new_station_keeps_no_text_of_the_old_one() {
    let mut pieces = messages_of("rtcm/station_in_b.rtcm3");
    let steps = pieces.len() + 1;
    pieces.push(messages_of("rtcm/station_handover.rtcm3").swap_remove(0));
    let mut rig = rig(pieces, 8);
    let data = run_all(&mut rig, steps, Instant::now());
    let station = data.station.expect("a station");
    assert_eq!(station.station_id, Some(1));
    assert_eq!(station.receiver_type, "");
    assert_eq!(station.antenna_descriptor, "");
}

// The file has no message 1005 or 1006: its station has an id and no place.
#[test]
fn a_station_without_a_place_message_has_no_place() {
    let bytes = read_bytes("rtcm/GMSD7_20121014_bdt.rtcm3");
    let pieces: Vec<Vec<u8>> = bytes.chunks(4096).map(<[u8]>::to_vec).collect();
    let steps = pieces.len();
    let mut rig = rig(pieces, 8);
    let station = run_all(&mut rig, steps, Instant::now())
        .station
        .expect("a station");
    assert_eq!(station.station_id, Some(611));
    assert_eq!(station.position.into_array(), [0.0; 3]);
}

// Nobody reads: the channel of one slot is full, the steps go on and the events join.
// One message 1005 of 25 bytes comes each second for 700 s.
#[test]
fn joined_events_keep_the_totals_and_drop_old_times() {
    let frame = messages_of("rtcm/station_handover.rtcm3").swap_remove(0);
    assert_eq!(frame.len(), 25);
    let mut rig = rig(vec![frame; 700], 1);
    let start = Instant::now();
    for i in 0..700 {
        let flow = rig.session.step(start + Duration::from_secs(i));
        assert_eq!(flow, CasterFlow::Continue);
    }
    let mut total = CasterData::default();
    take_data(&rig.events, &mut total);
    rig.session.sink.flush();
    let Ok(CasterEvent::Data(joined)) = rig.events.try_recv() else {
        panic!("one joined event waits");
    };
    let newest = start + Duration::from_secs(699);
    let kept = |at: Instant| newest - at <= HISTORY_WINDOW;
    assert!(joined.reads.iter().all(|&(at, _)| kept(at)));
    assert!(joined.messages.iter().all(|&(at, _)| kept(at)));
    // The reads at 99 s to 699 s.
    assert_eq!(joined.messages.len(), 601);
    total.join(*joined);
    assert_eq!(numbers(&total), BTreeMap::from([(1005, 700)]));
    assert_eq!(total.bytes, 700 * 25);
    assert_eq!(total.reader.frames, 700);
    assert!(rig.events.try_recv().is_err(), "nothing else waits");
}

#[test]
fn the_position_goes_to_the_caster_and_the_first_error_ends() {
    let link = FakeCaster {
        reads: VecDeque::from([Ok(Vec::new()), Err(ErrorKind::ConnectionReset)]),
        ..FakeCaster::default()
    };
    let written = Arc::clone(&link.written);
    let mut rig = rig_over(link, 8);
    let start = Instant::now();
    let fix = gga_fix(&live(noon_pvt(), start), start).expect("a fix");
    rig.commands.send(CasterCommand::Gga(true)).unwrap();
    rig.commands
        .send(CasterCommand::Fix(fix.clone(), start))
        .unwrap();
    assert_eq!(rig.session.step(start), CasterFlow::Continue);
    assert_eq!(*written.lock().unwrap(), gga(&fix).into_bytes());
    assert!(matches!(rig.events.try_recv(), Ok(CasterEvent::GgaSent(at)) if at == start));
    assert_eq!(
        rig.session.step(start),
        CasterFlow::Ended("input or output error: connection reset".to_owned())
    );
}

#[test]
fn a_port_that_is_gone_is_forgotten_and_the_switch_goes_at_once() {
    let mut rig = rig(vec![vec![1, 2, 3]], 8);
    let (port, port_receiver) = mpsc::channel();
    rig.commands.send(CasterCommand::Port(Some(port))).unwrap();
    rig.commands.send(CasterCommand::Forward(false)).unwrap();
    assert_eq!(rig.session.step(Instant::now()), CasterFlow::Continue);
    let handed = handed_over(&port_receiver);
    // The switch first, with no bytes; then the read.
    assert_eq!(handed.len(), 2);
    assert!(handed[0].bytes.is_empty() && !handed[0].forward);
    assert_eq!(handed[1].bytes, [1, 2, 3]);
    drop(port_receiver);
    rig.commands.send(CasterCommand::Forward(false)).unwrap();
    assert_eq!(rig.session.step(Instant::now()), CasterFlow::Continue);
    assert!(rig.session.port.is_none());
}

// Each connection has one number, and a later one a greater number.
#[test]
fn each_connection_gives_its_messages_one_number() {
    let numbers = |rig: &mut Rig| {
        let (port, port_receiver) = mpsc::channel();
        rig.commands.send(CasterCommand::Port(Some(port))).unwrap();
        rig.commands.send(CasterCommand::Forward(false)).unwrap();
        for _ in 0..2 {
            assert_eq!(rig.session.step(Instant::now()), CasterFlow::Continue);
        }
        let handed = handed_over(&port_receiver);
        assert_eq!(handed.len(), 3, "the switch and two reads");
        let numbers: Vec<u32> = handed.iter().map(|c| c.connection).collect();
        assert!(numbers.iter().all(|&n| n == numbers[0]), "{numbers:?}");
        numbers[0]
    };
    let first = numbers(&mut rig(vec![vec![1], vec![2]], 8));
    let second = numbers(&mut rig(vec![vec![1], vec![2]], 8));
    assert!(first > 0 && second > first, "{first} {second}");
}

#[test]
fn a_dropped_connection_reads_and_sends_nothing() {
    let link = FakeCaster {
        reads: VecDeque::from([Ok(vec![1])]),
        ..FakeCaster::default()
    };
    let read_calls = Arc::clone(&link.read_calls);
    let mut rig = rig_over(link, 8);
    let (port, port_receiver) = mpsc::channel();
    rig.commands.send(CasterCommand::Port(Some(port))).unwrap();
    drop(rig.commands);
    assert_eq!(rig.session.start(Instant::now()), CasterFlow::Dropped);
    assert_eq!(rig.session.step(Instant::now()), CasterFlow::Dropped);
    assert_eq!(*read_calls.lock().unwrap(), 0);
    assert!(handed_over(&port_receiver).is_empty());
    assert!(rig.events.try_recv().is_err());
}

/// The GPST of these calendar fields.
fn gpst(fields: [f64; 6]) -> Time {
    Time::from_calendar(CalendarFields::from_raw(fields)).expect("time")
}

/// The satellites of each epoch of a RINEX 3 observation file, sorted (RINEX 3.04,
/// table A3: a line `>` with the count, then one line for each satellite that starts
/// with its id).
fn rinex_epochs(name: &str) -> Vec<Vec<Satellite>> {
    let text = String::from_utf8(read_bytes(name)).expect("text");
    let mut lines = text
        .lines()
        .skip_while(|line| !line.contains("END OF HEADER"));
    lines.next();
    let mut epochs = Vec::new();
    while let Some(line) = lines.next() {
        assert!(line.starts_with('>'), "{line}");
        let count: usize = line[32..35].trim().parse().expect("count");
        let mut satellites: Vec<Satellite> = (0..count)
            .map(|_| lines.next().expect("a satellite")[..3].parse().expect("id"))
            .collect();
        satellites.sort();
        epochs.push(satellites);
    }
    epochs
}

/// The data of each step of a session that knows the time `time`, one step for each
/// piece.
fn steps_of(pieces: Vec<Vec<u8>>, time: Option<Time>) -> Vec<CasterData> {
    let steps = pieces.len();
    let link = FakeCaster {
        reads: pieces.into_iter().map(Ok).collect(),
        ..FakeCaster::default()
    };
    let mut rig = rig_at(link, 8, time);
    (0..steps)
        .map(|_| {
            assert_eq!(rig.session.step(Instant::now()), CasterFlow::Continue);
            let mut data = CasterData::default();
            take_data(&rig.events, &mut data);
            data
        })
        .collect()
}

/// The sorted satellites of each set, in order.
fn sets(steps: &[CasterData]) -> Vec<Vec<Satellite>> {
    steps
        .iter()
        .filter_map(|data| data.satellites.as_ref())
        .map(|set| {
            let mut satellites = set.satellites.clone();
            satellites.sort();
            satellites
        })
        .collect()
}

fn count_of(set: &[Satellite], system: System) -> usize {
    set.iter()
        .filter(|satellite| satellite.system() == system)
        .count()
}

/// The time of the start of the stored run on `testglo.rtcm3`
/// (`testdata/reference/commands.txt`).
const TESTGLO_TIME: [f64; 6] = [2009.0, 12.0, 18.0, 23.0, 7.0, 0.0];

// The observation file that `convbin` of RTKLIB-EX made from the stream lists the
// satellites of each of its 186 epochs.
#[test]
fn each_epoch_gives_the_satellites_of_the_reference_file() {
    let expected = rinex_epochs("reference/testglo_304.obs");
    assert_eq!(expected.len(), 186);
    let first = &expected[0];
    assert_eq!(count_of(first, System::Gps), 9);
    assert_eq!(count_of(first, System::Sbas), 2);
    assert_eq!(count_of(first, System::Glonass), 6);
    let pieces = messages_of("rtcm/testglo.rtcm3");
    assert_eq!(sets(&steps_of(pieces, Some(gpst(TESTGLO_TIME)))), expected);
}

// Messages of station 4095 stand after each observation message of station 0, inside
// the epochs (after GPS) and between them (after GLONASS): the decoder of the
// observations does not see them, so the base is shown and no set is lost.
#[test]
fn station_messages_with_another_id_lose_no_epoch() {
    let station = messages_of("rtcm/station_in_b.rtcm3");
    let mut pieces = Vec::new();
    for message in messages_of("rtcm/testglo.rtcm3") {
        let number = read_rtcm3_frames(&message, message.len()).0[0].number();
        pieces.push(message);
        if number == 1004 || number == 1012 {
            pieces.extend(station.iter().cloned());
        }
    }
    let steps = steps_of(pieces, Some(gpst(TESTGLO_TIME)));
    assert_eq!(sets(&steps), rinex_epochs("reference/testglo_304.obs"));
    let shown = |data: &CasterData| {
        data.station
            .as_ref()
            .is_some_and(|station| station.station_id == Some(4095))
    };
    assert!(steps.iter().any(shown));
}

// MSM messages of four systems, over the end of a week; the time and the file are those
// of the stored `convbin` run.
#[test]
fn msm_epochs_give_the_satellites_of_the_reference_file() {
    let expected = rinex_epochs("reference/GMSD7_20121014_bdt_304.obs");
    assert_eq!(expected.len(), 257);
    let first = &expected[0];
    assert_eq!(count_of(first, System::Gps), 12);
    assert_eq!(count_of(first, System::Glonass), 6);
    assert_eq!(count_of(first, System::Qzss), 1);
    assert_eq!(count_of(first, System::BeiDou), 8);
    let pieces = messages_of("rtcm/GMSD7_20121014_bdt.rtcm3");
    let time = gpst([2012.0, 10.0, 13.0, 23.0, 59.0, 44.0]);
    assert_eq!(sets(&steps_of(pieces, Some(time))), expected);
}

// Six epochs of GPS (1004) and GLONASS (1012), of stations 1, 2 and 1.
#[test]
fn a_new_station_loses_no_epoch() {
    let pieces = messages_of("rtcm/station_handover.rtcm3");
    let sets = sets(&steps_of(pieces, Some(gpst(TESTGLO_TIME))));
    assert_eq!(sets.len(), 6);
    for set in sets {
        assert!(count_of(&set, System::Gps) > 0 && count_of(&set, System::Glonass) > 0);
    }
}

#[test]
fn without_a_time_there_are_no_satellites_and_the_rest_works() {
    let steps = steps_of(messages_of("rtcm/station_handover.rtcm3"), None);
    assert!(steps.iter().all(|data| data.satellites.is_none()));
    assert_eq!(
        steps.iter().filter(|data| data.station.is_some()).count(),
        6
    );
    let messages: usize = steps.iter().map(|data| data.messages.len()).sum();
    assert_eq!(messages, 18);
}

/// A port thread over a fake port.
struct PortRig {
    session: Session<FakeCaster>,
    commands: Sender<Command>,
    written: Arc<Mutex<Vec<u8>>>,
    /// Kept, so that the port thread can send its events.
    _events: Receiver<Event>,
}

fn port() -> PortRig {
    let link = FakeCaster::default();
    let written = Arc::clone(&link.written);
    let (commands, command_receiver) = mpsc::channel();
    let (sender, events) = mpsc::sync_channel(EVENT_CHANNEL_SIZE);
    let sink = EventSink::new(sender, Box::new(|| {}));
    // A read that gives nothing is never too fast for a timeout of zero.
    let session = Session::new(link, sink, command_receiver, Duration::ZERO, Vec::new());
    PortRig {
        session,
        commands,
        written,
        _events: events,
    }
}

// The switch is off at the start: the port gets nothing. With it on, the port gets the
// good messages of the file, in order: 57,873 bytes, those of the stored list. A message
// with one changed byte of its payload does not come.
#[test]
fn the_receiver_gets_the_good_messages_only_while_the_switch_is_on() {
    let file = read_bytes("rtcm/testglo.rtcm3");
    let messages = messages_of("rtcm/testglo.rtcm3");
    let mut changed = file.clone();
    // Byte 5 of the first message is in its payload.
    let first = file
        .windows(messages[0].len())
        .position(|window| window == messages[0])
        .expect("the first message");
    changed[first + 5] ^= 0xff;
    for (stream, on, expected) in [
        (&file, false, Vec::new()),
        (&file, true, messages.concat()),
        (&changed, true, messages[1..].concat()),
    ] {
        let pieces: Vec<Vec<u8>> = stream.chunks(1000).map(<[u8]>::to_vec).collect();
        let steps = pieces.len();
        let mut rig = rig(pieces, 8);
        let mut port = port();
        rig.commands
            .send(CasterCommand::Port(Some(port.commands.clone())))
            .unwrap();
        if on {
            rig.commands.send(CasterCommand::Forward(true)).unwrap();
        }
        // One step of the port for each read of the caster: nothing waits too long.
        for _ in 0..steps {
            assert_eq!(rig.session.step(Instant::now()), CasterFlow::Continue);
            assert_eq!(port.session.step(), Flow::Continue);
        }
        for _ in 0..4 {
            assert_eq!(port.session.step(), Flow::Continue);
        }
        assert_eq!(*port.written.lock().unwrap(), expected, "{on}");
    }
    assert_eq!(messages.concat().len(), 57_873);
}

/// Time limit of each wait of a thread test.
const WAIT: Duration = Duration::from_secs(10);

/// A fake caster that says when it is dropped, which is when its thread ends.
struct Watched(FakeCaster, Sender<()>);

impl ByteLink for Watched {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.0.read(buffer)
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.0.write_all(bytes)
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        let _ = self.1.send(());
    }
}

// The connect ends after the program has dropped the connection: nothing is read and
// the port thread gets nothing. The events have no reader left.
#[test]
fn a_connection_that_is_made_late_sends_nothing() {
    let caster = FakeCaster {
        reads: VecDeque::from([Ok(vec![1])]),
        ..FakeCaster::default()
    };
    let read_calls = Arc::clone(&caster.read_calls);
    let written = Arc::clone(&caster.written);
    let (release, wait) = mpsc::channel::<()>();
    let (ended, end) = mpsc::channel();
    let handle = CasterHandle::spawn_with(
        move || {
            let _ = wait.recv_timeout(WAIT);
            Ok(Watched(caster, ended))
        },
        None,
        Box::new(|| {}),
    )
    .expect("a thread");
    let (port, port_receiver) = mpsc::channel();
    assert!(handle.send(CasterCommand::Port(Some(port))));
    assert!(handle.send(CasterCommand::Gga(true)));
    drop(handle);
    release.send(()).expect("the thread waits");
    end.recv_timeout(WAIT).expect("the thread ends");
    assert_eq!(*read_calls.lock().unwrap(), 0);
    assert!(written.lock().unwrap().is_empty());
    assert!(port_receiver.try_recv().is_err());
}

#[test]
fn dropping_the_handle_ends_the_thread_of_a_quiet_caster() {
    let (ended, end) = mpsc::channel();
    let handle = CasterHandle::spawn_with(
        move || Ok(Watched(FakeCaster::default(), ended)),
        None,
        Box::new(|| {}),
    )
    .expect("a thread");
    assert!(matches!(
        handle.recv_timeout(WAIT),
        Ok(CasterEvent::Connected(_))
    ));
    drop(handle);
    end.recv_timeout(WAIT).expect("the thread ends");
}

/// The settings of a caster on this computer with the made-up user `user`, password
/// `pw`.
fn local_caster(port: u16) -> NtripSettings {
    let mut settings = NtripSettings::new("127.0.0.1", "MOUNT");
    settings.port = port;
    settings.user = "user".to_owned();
    settings.password = "pw".to_owned();
    settings
}

/// A handle that connects to the caster of `settings` over loopback.
fn connect(settings: NtripSettings) -> CasterHandle {
    CasterHandle::spawn_with(
        move || repeat_connect(|| NtripClient::connect(&settings, CONNECT_TIMEOUT)),
        None,
        Box::new(|| {}),
    )
    .expect("a thread")
}

/// The events up to the last one.
fn events_to_end(handle: &CasterHandle) -> Vec<CasterEvent> {
    let mut events = Vec::new();
    loop {
        let event = handle.recv_timeout(WAIT).expect("an event before the end");
        let last = matches!(event, CasterEvent::Ended { .. });
        events.push(event);
        if last {
            return events;
        }
    }
}

// The request holds the mountpoint and `user:pw` in base64 (`dXNlcjpwdw==`, RFC 4648);
// data and the GGA sentence arrive; the close of the caster ends with a reason.
#[test]
fn a_local_caster_gets_the_request_and_the_position_and_gives_data() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let port = listener.local_addr().expect("address").port();
    let message = messages_of("rtcm/station_handover.rtcm3").swap_remove(0);
    let sent = message.clone();
    let caster = std::thread::spawn(move || {
        let mut stream = accept_before(&listener);
        let request = read_request(&mut stream);
        stream.write_all(b"ICY 200 OK\r\n").expect("answer");
        stream.write_all(&sent).expect("data");
        let line = read_until(&mut stream, b"\n", 256);
        (request, line)
    });
    let handle = connect(local_caster(port));
    let start = Instant::now();
    let fix = gga_fix(&live(noon_pvt(), start), start).expect("a fix");
    assert!(handle.send(CasterCommand::Gga(true)));
    assert!(handle.send(CasterCommand::Fix(fix.clone(), start)));
    let events = events_to_end(&handle);
    let (request, line) = caster.join().expect("the caster");
    let request = String::from_utf8(request).expect("text");
    assert!(request.starts_with("GET /MOUNT HTTP/1.0\r\n"), "{request}");
    assert!(request.contains("\r\nAuthorization: Basic dXNlcjpwdw==\r\n"));
    assert_eq!(line, gga(&fix).into_bytes());

    assert!(matches!(events[0], CasterEvent::Connected(_)));
    let mut total = CasterData::default();
    let mut positions = 0;
    for event in events {
        match event {
            CasterEvent::Data(data) => total.join(*data),
            CasterEvent::GgaSent(_) => positions += 1,
            CasterEvent::Ended { reason, .. } => {
                assert_eq!(reason, "input or output error: disconnected");
            }
            CasterEvent::Connected(_) => (),
        }
    }
    assert_eq!(positions, 1);
    assert_eq!(total.bytes, message.len() as u64);
    assert_eq!(numbers(&total), BTreeMap::from([(1005, 1)]));
}

// The reason of a refusal holds neither the user nor the password.
#[test]
fn a_refusal_ends_with_a_reason_without_the_password() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let port = listener.local_addr().expect("address").port();
    let caster = std::thread::spawn(move || {
        let mut stream = accept_before(&listener);
        read_request(&mut stream);
        stream
            .write_all(b"HTTP/1.0 401 Unauthorized\r\n\r\n")
            .expect("answer");
        stream
    });
    let handle = connect(local_caster(port));
    let events = events_to_end(&handle);
    drop(caster.join().expect("the caster"));
    let [CasterEvent::Ended { reason, .. }] = events.as_slice() else {
        panic!("only the end");
    };
    assert!(reason.starts_with("NTRIP caster refused: "), "{reason}");
    assert!(
        !reason.contains("pw") && !reason.contains("dXNl"),
        "{reason}"
    );
}

/// A port that gives nothing and takes everything.
struct SilentPort;

impl ByteLink for SilentPort {
    fn read(&mut self, _: &mut [u8]) -> Result<usize, rtklib2_stream::Error> {
        std::thread::sleep(Duration::from_millis(5));
        Ok(0)
    }

    fn write_all(&mut self, _: &[u8]) -> Result<(), rtklib2_stream::Error> {
        Ok(())
    }
}

// A whole connection with a port that records: no event of the caster or of the port
// and no file name holds the user, the password or their base64 form.
#[test]
fn no_event_and_no_file_name_holds_the_user_or_the_password() {
    let folder = std::env::temp_dir().join(format!("rtklib2-secrets-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let port = SessionHandle::over_thread(|commands, events| {
        let sink = EventSink::new(events, Box::new(|| {}));
        let timeout = Duration::from_millis(100);
        Session::new(SilentPort, sink, commands, timeout, Vec::new()).run();
    });
    assert!(port.send(Command::StartRecording(folder.join("ubx_a.ubx"))));

    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let address = listener.local_addr().expect("address").port();
    let (close, closed) = mpsc::channel::<()>();
    let message = messages_of("rtcm/station_in_b.rtcm3").swap_remove(0);
    let caster = std::thread::spawn(move || {
        let mut stream = accept_before(&listener);
        read_request(&mut stream);
        stream.write_all(b"ICY 200 OK\r\n").expect("answer");
        stream.write_all(&message).expect("data");
        let _ = closed.recv_timeout(WAIT);
    });
    let handle = connect(local_caster(address));
    assert!(handle.send(CasterCommand::Port(Some(port.commands()))));

    let mut texts = Vec::new();
    let start = Instant::now();
    let mut stopped = false;
    let mut close = Some(close);
    while !stopped {
        assert!(start.elapsed() < WAIT, "{texts:?}");
        std::thread::yield_now();
        while let Ok(event) = port.try_recv() {
            match &event {
                Event::Corrections(PortCorrections::FileStarted(_)) => close = None,
                Event::Corrections(PortCorrections::FileStopped { .. }) => stopped = true,
                _ => (),
            }
            texts.push(format!("{event:?}"));
        }
        if close.is_none() {
            // The caster has closed; after its end the recording stops.
            if let Ok(CasterEvent::Ended { reason, .. }) = handle.try_recv() {
                texts.push(reason);
                assert!(port.send(Command::StopRecording));
            }
        }
    }
    caster.join().expect("the caster");
    drop(port);

    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .expect("the folder")
        .map(|file| {
            file.expect("a file")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    std::fs::remove_dir_all(&folder).expect("removed");
    assert_eq!(names, ["rtcm_a.rtcm3", "ubx_a.ubx"]);
    let folder = folder.display().to_string();
    for text in texts.iter().chain(&names) {
        // The folder of temporary files can have any name.
        let text = text.replace(&folder, "");
        for secret in ["user", "pw", "dXNlcjpwdw"] {
            assert!(!text.contains(secret), "{secret}: {text}");
        }
    }
}

/// A caster whose read drops the connection of the program and then gives a message.
struct DropsInRead(Option<Sender<CasterCommand>>, Vec<u8>);

impl ByteLink for DropsInRead {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.0 = None;
        buffer[..self.1.len()].copy_from_slice(&self.1);
        Ok(self.1.len())
    }

    fn write_all(&mut self, _: &[u8]) -> Result<(), Error> {
        Ok(())
    }
}

#[test]
fn a_connection_that_is_dropped_during_a_read_hands_nothing_over() {
    let (commands, command_receiver) = mpsc::channel();
    let (port, port_receiver) = mpsc::channel();
    commands.send(CasterCommand::Port(Some(port))).unwrap();
    commands.send(CasterCommand::Forward(true)).unwrap();
    let message = messages_of("rtcm/station_in_b.rtcm3").swap_remove(0);
    let link = DropsInRead(Some(commands), message);
    let (event_sender, events) = mpsc::sync_channel(8);
    let mut session =
        CasterSession::new(link, command_receiver, event_sender, Box::new(|| {}), None);
    assert_eq!(session.step(Instant::now()), CasterFlow::Dropped);
    assert!(handed_over(&port_receiver).is_empty());
    assert!(events.try_recv().is_err());
}

// A caster can send more in the kept time than memory should hold: here 150,000 reads
// and messages of one moment. The oldest go, the totals stay.
#[test]
fn joined_events_are_bounded_by_size_too() {
    let at = Instant::now();
    let mut total = CasterData::default();
    for _ in 0..150 {
        let mut data = CasterData::default();
        data.reads.extend((0..1000).map(|_| (at, 8)));
        data.messages.extend((0..1000).map(|_| (at, 1004)));
        total.join(data);
    }
    assert_eq!(total.reads.len(), MOST_WAITING);
    assert_eq!(total.messages.len(), MOST_WAITING);
    assert_eq!(numbers(&total), BTreeMap::from([(1004, 150_000)]));
    let bytes: usize = total.reads.iter().map(|read| read.1).sum();
    assert_eq!(bytes, 150_000 * 8);
}
