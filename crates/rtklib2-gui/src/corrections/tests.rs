use std::io::{ErrorKind, Write};
use std::net::TcpListener;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rtklib2_formats::rtcm3::Rtcm3Frame;
use rtklib2_stream::Error;

use super::*;
use crate::live_spp::tests::live;
use crate::ntrip_session::tests::loopback::{
    NO_BUFFER_SPACE, accept_before, read_request, repeat_connect, try_accept_before,
};
use crate::ntrip_session::tests::{messages_of, noon_pvt};
use crate::session::{ByteLink, EventSink, Flow, Session};

/// Time limit of each wait for a thread.
pub(crate) const WAIT: Duration = Duration::from_secs(10);

/// A caster that gives what the test sends it, and passes on what is written to it. A
/// dropped sender closes it.
pub(crate) struct Fed(Receiver<Vec<u8>>, Sender<Vec<u8>>);

impl ByteLink for Fed {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        match self.0.recv_timeout(Duration::from_millis(5)) {
            Ok(bytes) => {
                buffer[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(0),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(Error::Io(ErrorKind::UnexpectedEof.into()))
            }
        }
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let _ = self.1.send(bytes.to_vec());
        Ok(())
    }
}

/// A connection to a [`Fed`] caster, the sender that feeds it and what is written to it.
pub(crate) fn fed() -> (CasterHandle, Sender<Vec<u8>>, Receiver<Vec<u8>>) {
    let (feed, link) = mpsc::channel();
    let (sent, written) = mpsc::channel();
    let link = Fed(link, sent);
    let handle = CasterHandle::spawn_with(move || Ok(link), None, Box::new(|| {}));
    (handle.expect("a thread"), feed, written)
}

/// Polls until `done` holds; each round waits for the threads.
pub(crate) fn poll_until(
    corrections: &mut Corrections,
    done: impl Fn(&Corrections) -> bool,
) -> Option<String> {
    let start = Instant::now();
    let mut status = None;
    while !done(corrections) {
        assert!(start.elapsed() < WAIT, "nothing came");
        std::thread::yield_now();
        status = corrections.poll(Instant::now()).or(status);
    }
    status
}

fn filled() -> Corrections {
    let mut corrections = Corrections::default();
    corrections.form.caster = "caster.example".to_owned();
    corrections.form.user = "user".to_owned();
    corrections.form.password = Secret("pw".to_owned());
    corrections.form.mountpoint = "MOUNT".to_owned();
    corrections
}

#[test]
fn the_fields_are_checked_before_a_request() {
    let mut corrections = Corrections::default();
    assert_eq!(corrections.form.port, "2101");
    corrections.connect(None, Box::new(|| {}));
    let pick = "Enter a mountpoint, or pick one from the list.";
    assert_eq!(corrections.input_error.as_deref(), Some(pick));
    corrections.form.mountpoint = "MOUNT".to_owned();
    corrections.connect(None, Box::new(|| {}));
    assert_eq!(
        corrections.input_error.as_deref(),
        Some("Enter the caster.")
    );
    corrections.form.caster = "  ".to_owned();
    corrections.get_list(|| {});
    assert_eq!(
        corrections.input_error.as_deref(),
        Some("Enter the caster.")
    );
    corrections.form.caster = "caster.example".to_owned();
    for port in ["", "0", "65536", "21o1"] {
        corrections.form.port = port.to_owned();
        corrections.connect(None, Box::new(|| {}));
        let wrong = format!("Wrong port: \"{port}\"");
        assert_eq!(corrections.input_error, Some(wrong));
    }
    assert_eq!(corrections.state, State::Idle);
    assert!(!corrections.is_open());
}

#[test]
fn the_password_is_in_no_debug_text() {
    assert_eq!(format!("{:?}", Secret("pw".to_owned())), "(hidden)");
}

/// The end of a list that the work gives.
fn list_after(
    work: impl FnOnce() -> Result<Vec<SourceTableEntry>, String> + Send + 'static,
) -> Table {
    let mut corrections = filled();
    corrections.read_list(Job::start("test", |_| work(), || {}));
    assert!(corrections.is_busy());
    poll_until(&mut corrections, |c| !c.is_busy());
    corrections.table
}

#[test]
fn each_end_of_the_reading_of_the_list_ends_it() {
    assert!(matches!(list_after(|| Ok(Vec::new())), Table::Rows(rows) if rows.is_empty()));
    let late = list_after(|| Err("input or output error: timed out".to_owned()));
    assert!(matches!(late, Table::Failed(text)
        if text == "No list: input or output error: timed out"));
    let gone = list_after(|| panic!("made-up panic"));
    assert!(matches!(gone, Table::Failed(text) if text == "No list: the work ended."));

    let mut corrections = filled();
    let (release, wait) = mpsc::channel::<()>();
    let work = move |_: &_| {
        let _ = wait.recv_timeout(WAIT);
        Ok(Vec::new())
    };
    corrections.read_list(Job::start("test", work, || {}));
    corrections.disconnect(Instant::now());
    assert!(matches!(corrections.table, Table::None));
    assert!(!corrections.is_busy());
    drop(release);
}

/// The list that a caster on this computer gives that answers `answer` and closes.
fn list_from(answer: &'static [u8]) -> Table {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let port = listener.local_addr().expect("address").port();
    let caster = std::thread::spawn(move || {
        let mut stream = accept_before(&listener);
        let mut request = [0u8; 1024];
        let _ = std::io::Read::read(&mut stream, &mut request);
        stream.write_all(answer).expect("answer");
    });
    let mut corrections = filled();
    corrections.form.caster = "127.0.0.1".to_owned();
    corrections.form.port = port.to_string();
    // As `get_list`, with a connect that is repeated when the system has no room.
    let settings = corrections.form.settings("").expect("the fields");
    let work = move |_: &_| {
        repeat_connect(|| source_table(&settings, CONNECT_TIMEOUT))
            .map_err(|error| error.to_string())
    };
    corrections.read_list(Job::start("test", work, || {}));
    poll_until(&mut corrections, |c| !c.is_busy());
    caster.join().expect("the caster");
    corrections.table
}

#[test]
fn a_local_caster_gives_its_list_or_a_reason() {
    let table = b"SOURCETABLE 200 OK\r\n\r\n\
        STR;MOUNT;City;RTCM 3.2;1004;2;GPS;NET;XXX;10.00;20.00;1;0;gen;none;B;N;9600;\r\n\
        ENDSOURCETABLE\r\n";
    let Table::Rows(rows) = list_from(table) else {
        panic!("a list");
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].mountpoint, "MOUNT");
    for answer in [&b"HTTP/1.0 401 Unauthorized\r\n\r\n"[..], b"SOURCE"] {
        let Table::Failed(text) = list_from(answer) else {
            panic!("a reason");
        };
        assert!(text.starts_with("No list: "), "{text}");
        assert!(!text.contains("pw") && !text.contains("dXNlcjpwdw"));
    }
}

// `get_list` itself, with its own connect: it asks for the table of the caster, with no
// mountpoint (NTRIP: `GET /`), and takes the rows.
#[test]
fn get_list_asks_a_local_caster_for_its_table() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let port = listener.local_addr().expect("address").port();
    let caster = std::thread::spawn(move || {
        let mut stream = try_accept_before(&listener)?;
        let request = read_request(&mut stream);
        let answer = b"SOURCETABLE 200 OK\r\n\r\n\
            STR;MOUNT;City;RTCM 3.2;1004;2;GPS;NET;XXX;10.00;20.00;1;0;gen;none;B;N;9600;\r\n\
            ENDSOURCETABLE\r\n";
        stream.write_all(answer).expect("answer");
        Some(request)
    });
    let mut corrections = filled();
    corrections.form.caster = "127.0.0.1".to_owned();
    corrections.form.port = port.to_string();
    // A system that has no room for the connect gives its number in the text.
    let no_room = format!("os error {NO_BUFFER_SPACE}");
    repeat_connect(|| {
        corrections.get_list(|| {});
        poll_until(&mut corrections, |c| !c.is_busy());
        match &corrections.table {
            Table::Failed(text) if text.contains(&no_room) => {
                Err(std::io::Error::from_raw_os_error(NO_BUFFER_SPACE))
            }
            _ => Ok(()),
        }
    })
    .expect("room for a connect");
    let Table::Rows(rows) = &corrections.table else {
        panic!("a list");
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].mountpoint, "MOUNT");
    let request = caster.join().expect("the caster").expect("a connect");
    assert!(request.starts_with(b"GET / HTTP/"), "{request:?}");
}

#[test]
fn another_caster_or_port_clears_the_list() {
    for change in [
        (|form: &mut Form| form.caster.push('x')) as fn(&mut Form),
        |form| form.port = "2102".to_owned(),
    ] {
        let mut corrections = filled();
        corrections.read_list(Job::start("test", |_| Ok(Vec::new()), || {}));
        poll_until(&mut corrections, |c| !c.is_busy());
        corrections.form.mountpoint = "OTHER".to_owned();
        corrections.follow_form();
        assert!(matches!(corrections.table, Table::Rows(_)));
        change(&mut corrections.form);
        corrections.follow_form();
        assert!(matches!(corrections.table, Table::None));
    }
}

/// A connection whose link is made by `connect`.
fn opened(connect: impl FnOnce() -> Result<Fed, Error> + Send + 'static) -> Corrections {
    let mut corrections = filled();
    let handle = CasterHandle::spawn_with(connect, None, Box::new(|| {}));
    corrections.open(handle.expect("a thread"));
    assert_eq!(corrections.state, State::Connecting);
    assert!(corrections.is_busy());
    corrections
}

#[test]
fn each_end_of_connecting_ends_it() {
    let refused = rtklib2_formats::ntrip::Refusal::Unauthorized;
    for error in [
        Error::NtripRefused(refused),
        Error::Io(ErrorKind::TimedOut.into()),
    ] {
        let said = error.to_string();
        let mut corrections = opened(|| Err(error));
        let status = poll_until(&mut corrections, |c| !c.is_open());
        assert_eq!(status, Some(format!("The corrections ended: {said}")));
        assert_eq!(corrections.state, State::Ended(said));
    }

    let (feed, link) = mpsc::channel::<Vec<u8>>();
    let mut corrections = opened(|| Ok(Fed(link, mpsc::channel().0)));
    poll_until(&mut corrections, |c| c.state == State::Connected);
    drop(feed);
    let status = poll_until(&mut corrections, |c| !c.is_open());
    assert!(status.is_some());
    assert!(matches!(corrections.state, State::Ended(_)));
    assert!(corrections.received.ended_at.is_some());

    let (release, wait) = mpsc::channel::<()>();
    let mut corrections = opened(move || {
        let _ = wait.recv_timeout(WAIT);
        Err(Error::Io(ErrorKind::TimedOut.into()))
    });
    corrections.disconnect(Instant::now());
    assert_eq!(corrections.state, State::Idle);
    assert!(!corrections.is_open());
    drop(release);
}

#[test]
fn data_of_a_caster_fill_the_values_and_stay_after_the_end() {
    let (handle, feed, _) = fed();
    let mut corrections = filled();
    corrections.open(handle);
    let message = messages_of("rtcm/station_in_b.rtcm3").swap_remove(0);
    let size = message.len() as u64;
    feed.send(message).expect("fed");
    poll_until(&mut corrections, |c| c.received.bytes == size);
    assert!(corrections.received.station.is_some());
    assert_eq!(corrections.received.counts.total(), 1);
    assert!(corrections.wants_repaint(Instant::now()));
    drop(feed);
    poll_until(&mut corrections, |c| !c.is_open());
    assert_eq!(corrections.received.bytes, size);
    let last = corrections.received.last_data.expect("data");
    assert!(!corrections.wants_repaint(last + Duration::from_secs(4)));
}

// A new connection starts with nothing of the one before.
#[test]
fn a_new_connection_empties_the_values() {
    let mut corrections = filled();
    corrections.received.bytes = 7;
    corrections.received.counts.record(1005, Instant::now());
    corrections.gga_sent = Some(Instant::now());
    corrections.open(fed().0);
    assert_eq!(corrections.received.bytes, 0);
    assert_eq!(corrections.received.counts.total(), 0);
    assert_eq!(corrections.gga_sent, None);
}

// Counts whose arrival times are gone still count.
#[test]
fn old_counts_are_added_to_the_table() {
    let mut corrections = filled();
    let at = Instant::now();
    let mut data = CasterData::default();
    data.older
        .insert(1004, crate::ntrip_session::Older { count: 3, last: at });
    data.messages.push_back((at, 1004));
    corrections.take(CasterEvent::Data(Box::new(data)));
    let rows = corrections.received.counts.rows(at);
    assert_eq!((rows[0].key, rows[0].count), (1004, 4));
}

fn entry(mountpoint: &str, nmea: Option<u8>) -> SourceTableEntry {
    let line = format!(
        "STR;{mountpoint};City;RTCM 3.2;;2;GPS;NET;XXX;10.00;20.00;{};0;gen;none;B;N;9600;\r\nENDSOURCETABLE\r\n",
        nmea.map_or(String::new(), |n| n.to_string())
    );
    let mut rows = rtklib2_formats::ntrip::parse_source_table(&line).expect("a row");
    rows.swap_remove(0)
}

#[test]
fn a_pick_sets_the_mountpoint_and_the_position_box() {
    let mut corrections = filled();
    let hidden = "A\u{202e}B";
    corrections.table = Table::Rows(vec![
        entry(hidden, Some(1)),
        entry("ZERO", Some(0)),
        entry("NONE", None),
    ]);
    for (row, wants) in [(0, true), (1, false), (0, true), (2, false)] {
        corrections.set_gga(!wants);
        corrections.pick(row);
        assert_eq!(corrections.gga(), wants, "{row}");
    }
    corrections.set_gga(true);
    assert!(corrections.gga(), "the choice of the user stays");
    corrections.pick(0);
    let settings = corrections.form.settings(&corrections.form.mountpoint);
    assert_eq!(settings.expect("good fields").mountpoint, hidden);
}

fn counts(written: u64, waiting: u64, left_out: u64, file_bytes: u64) -> PortCorrections {
    PortCorrections::Counts(PortCounts {
        written,
        waiting,
        left_out,
        file_bytes,
    })
}

// The port counts from its own connect; the view counts from that of the caster.
#[test]
fn the_counts_go_on_across_the_connections_of_the_port() {
    let mut corrections = filled();
    let port = || Some(mpsc::channel().0);
    corrections.set_port(port());
    corrections.port_event(&counts(10, 1, 2, 0));
    corrections.open(fed().0);
    assert_eq!(corrections.forwarded(), (0, 1, 0));
    corrections.port_event(&counts(15, 4, 3, 0));
    assert_eq!(corrections.forwarded(), (5, 4, 1));
    corrections.set_port(None);
    assert_eq!(corrections.forwarded(), (5, 0, 1));
    corrections.set_port(port());
    assert_eq!(corrections.forwarded(), (5, 0, 1));
    corrections.port_event(&counts(2, 0, 1, 0));
    assert_eq!(corrections.forwarded(), (7, 0, 2));
}

#[test]
fn the_file_takes_its_final_size_from_the_end() {
    let mut corrections = filled();
    let path = PathBuf::from("rtcm_a.rtcm3");
    corrections.port_event(&PortCorrections::FileStarted(path.clone()));
    corrections.port_event(&counts(0, 0, 0, 40));
    let (at, bytes) = (path.clone(), 40);
    assert_eq!(corrections.file, FileState::Recording { path: at, bytes });
    corrections.port_event(&PortCorrections::FileStopped {
        path: path.clone(),
        bytes: 55,
    });
    corrections.port_event(&counts(1, 0, 0, 0));
    assert_eq!(corrections.file, FileState::Saved { path, bytes: 55 });
    let failed = PortCorrections::FileFailed("Cannot create a: exists".to_owned());
    corrections.port_event(&failed);
    let said = "Cannot create a: exists. The recording of the receiver goes on.";
    assert_eq!(corrections.file, FileState::Failed(said.to_owned()));
}

// The position goes only while the box is on, and at once when it is switched on.
#[test]
fn the_newest_fix_goes_to_the_caster_while_its_box_is_on() {
    let (handle, _feed, written) = fed();
    let mut corrections = filled();
    corrections.open(handle);
    poll_until(&mut corrections, |c| c.state == State::Connected);
    let now = Instant::now();
    let data = live(noon_pvt(), now);
    corrections.follow_fix(&data, now);
    assert!(written.recv_timeout(Duration::from_millis(50)).is_err());
    corrections.set_gga(true);
    corrections.follow_fix(&data, now);
    let sentence = written.recv_timeout(WAIT).expect("a sentence");
    assert!(sentence.starts_with(b"$GPGGA,115959.75,"));
    poll_until(&mut corrections, |c| c.gga_sent.is_some());
}

// Two points 3 m and 4 m apart on two axes of ECEF are 5 m apart.
#[test]
fn the_distance_is_a_straight_line() {
    let from = [3_000_000.0, 4_000_000.0, 3_000_000.0];
    let to = [from[0] + 3.0, from[1], from[2] - 4.0];
    assert_eq!(distance_m(from, to), 5.0);
}

fn station(mountpoint: &str, lat: &str, lon: &str) -> SourceTableEntry {
    let mut one = entry(mountpoint, None);
    one.latitude = lat.parse().ok();
    one.longitude = lon.parse().ok();
    one
}

// On the equator one degree of longitude is 6,378,137 m * pi / 180 = 111,319.5 m of
// arc (WGS 84). The receiver stands at longitude 0, 500 m high: the height is not used.
#[test]
fn the_nearest_station_comes_first_and_one_without_a_place_last() {
    let entries = [
        station("FAR", "0", "2"),
        station("NOWHERE", "", ""),
        station("BAD", "91", "0"),
        station("NAN", "NaN", "0"),
        station("NEAR", "0", "1"),
    ];
    let receiver = [6_378_137.0 + 500.0, 0.0, 0.0];
    let rows = rows_in_order(&entries, Some(receiver));
    let order: Vec<usize> = rows.iter().map(|row| row.0).collect();
    assert_eq!(order, [4, 0, 1, 2, 3]);
    let near = rows[0].1.expect("a distance");
    assert!((near - 111_318.0).abs() < 2.0, "{near}");
    let plain: Vec<Row> = rows_in_order(&entries, None);
    assert!(plain.iter().enumerate().all(|(i, &row)| row == (i, None)));
}

// The rows are ordered again only after the receiver has moved by 100 m.
#[test]
fn the_order_follows_a_receiver_that_moves() {
    let mut corrections = filled();
    corrections.table = Table::Rows(vec![station("WEST", "0", "-1"), station("EAST", "0", "1")]);
    let at = |lon: f64| {
        let lon = lon.to_radians();
        Some([6_378_137.0 * lon.cos(), 6_378_137.0 * lon.sin(), 0.0])
    };
    let first = |corrections: &mut Corrections, lon| corrections.rows(at(lon))[0].0;
    assert_eq!(first(&mut corrections, -0.0004), 0);
    // 0.0008 degrees are 89 m: the order stays.
    assert_eq!(first(&mut corrections, 0.0004), 0);
    assert_eq!(first(&mut corrections, 0.5), 1);
}

// Messages wait for a slow port and the caster has ended: the box off still reaches the
// port thread, which forgets them.
#[test]
fn the_box_off_stops_the_writes_after_the_caster_has_ended() {
    let written = Arc::new(Mutex::new(Vec::new()));
    let link = Written(Arc::clone(&written));
    let (sender, _port_events) = mpsc::sync_channel(64);
    let sink = EventSink::new(sender, Box::new(|| {}));
    let (port, port_commands) = mpsc::channel();
    let mut session = Session::new(link, sink, port_commands, Duration::ZERO, Vec::new());

    let mut corrections = filled();
    corrections.open(fed().0);
    corrections.set_port(Some(port.clone()));
    corrections.set_forward(true);
    let frames = vec![Rtcm3Frame::from_payload(&[0x3e; 994]).expect("a frame"); 8];
    port.send(Command::Corrections(crate::session::Corrections {
        bytes: Vec::new(),
        frames,
        forward: true,
        connection: 1,
    }))
    .expect("sent");
    assert_eq!(session.step(), Flow::Continue);
    let before = written.lock().unwrap().len();
    assert_eq!(before, 3000);

    corrections.take(CasterEvent::Ended {
        reason: "made-up".to_owned(),
        at: Instant::now(),
    });
    assert!(!corrections.is_open());
    corrections.set_forward(false);
    for _ in 0..4 {
        assert_eq!(session.step(), Flow::Continue);
    }
    assert_eq!(written.lock().unwrap().len(), before);
}

/// A port that keeps what is written to it.
struct Written(Arc<Mutex<Vec<u8>>>);

impl ByteLink for Written {
    fn read(&mut self, _: &mut [u8]) -> Result<usize, Error> {
        Ok(0)
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }
}

// A thread that ends with no event, here by a panic, does not leave the state at
// `Connecting...`.
#[test]
fn a_thread_that_vanishes_ends_the_connection() {
    let mut corrections = opened(|| panic!("made-up panic"));
    let status = poll_until(&mut corrections, |c| !c.is_open());
    let said = "the connection thread ended";
    assert_eq!(corrections.state, State::Ended(said.to_owned()));
    assert_eq!(status, Some(format!("The corrections ended: {said}")));
}

#[test]
fn the_status_of_an_end_shows_no_hidden_character() {
    let mut corrections = filled();
    corrections.open(fed().0);
    let status = corrections.take(CasterEvent::Ended {
        reason: "no\u{2028}more\u{202e}".to_owned(),
        at: Instant::now(),
    });
    let expected = r"The corrections ended: no\u{2028}more\u{202e}";
    assert_eq!(status.as_deref(), Some(expected));
}
