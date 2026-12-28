//! The corrections of a caster with the receivers of the program: who gets them, and
//! what happens when a port or a caster comes and goes. No port and no network.

use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::time::{Duration, Instant};

use super::App;
use crate::corrections::State;
use crate::corrections::tests::{Fed, WAIT, fed};
use crate::live_spp::SwitchStep;
use crate::message::Latest;
use crate::ntrip_session::CasterHandle;
use crate::ntrip_session::tests::{messages_of, noon_pvt};
use crate::panels::corrections::Ask;
use crate::receivers::ReceiverId;
use crate::session::{Command, Event, SessionCore, SessionHandle};

/// How long a test waits for the port before it feeds the caster again.
const RETRY: Duration = Duration::from_millis(50);

/// The ends of a made-up port, as the test holds them.
pub(crate) type Port = (Receiver<Command>, SyncSender<Event>);

/// Gives the entry `id` a port with no thread. Drop the ends before the program.
pub(crate) fn plug(app: &mut App, id: ReceiverId) -> Port {
    let (session, commands, events) = SessionHandle::fed();
    let selected = app.receivers.selected().id();
    app.receivers.select(id);
    app.entry_mut().set_session(session);
    app.receivers.select(selected);
    (commands, events)
}

fn poll(app: &mut App) {
    let ctx = app.ctx.clone();
    app.poll(&ctx);
}

/// Feeds the caster a message again and again until the port gets corrections, because
/// its thread may read one before it has the port; returns their bytes.
fn corrections_at(app: &mut App, port: &Port, feed: &Sender<Vec<u8>>) -> Vec<u8> {
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < WAIT, "no corrections");
        feed.send(message()).expect("fed");
        poll(app);
        while let Ok(command) = port.0.recv_timeout(RETRY) {
            if let Command::Corrections(corrections) = command
                && !corrections.bytes.is_empty()
            {
                return corrections.bytes;
            }
        }
    }
}

fn message() -> Vec<u8> {
    messages_of("rtcm/station_in_b.rtcm3").swap_remove(0)
}

/// Two entries, A and B; B is selected.
fn two() -> (App, ReceiverId, ReceiverId) {
    let mut app = App::offline();
    let a = app.entry().id();
    let b = app.receivers.add_selected();
    (app, a, b)
}

/// The commands of the port, given to the part of a port thread that needs no port.
fn port_thread(port: &Port) -> SessionCore {
    let mut core = SessionCore::new();
    for command in port.0.try_iter() {
        match command {
            Command::StartSpp(run) => core.start_spp(run),
            Command::Corrections(data) => core.push_base(data.connection, &data.frames),
            _ => (),
        }
    }
    core
}

/// Gives the entry `id` the connection `handle`.
fn open(app: &mut App, id: ReceiverId, handle: CasterHandle) {
    let selected = app.receivers.selected().id();
    app.receivers.select(id);
    app.entry_mut().corrections.open(handle);
    app.receivers.select(selected);
}

#[test]
fn the_corrections_of_one_receiver_never_reach_the_port_of_another() {
    let (mut app, a, b) = two();
    let (port_a, port_b) = (plug(&mut app, a), plug(&mut app, b));
    let (handle, feed, _) = fed();
    open(&mut app, a, handle);
    for selected in [a, b] {
        app.receivers.select(selected);
        assert_eq!(corrections_at(&mut app, &port_a, &feed), message());
    }
    let others: Vec<Command> = port_b.0.try_iter().collect();
    assert!(others.is_empty(), "{others:?}");
    let other = app.receivers.get(b).expect("B");
    assert_eq!(other.corrections.state, State::Idle);
    assert_eq!(other.corrections.received.bytes, 0);
}

// Both receivers compute RTK and only A, which is not selected, has a caster: its base
// reaches its own run and not that of B. The method of each stays with its receiver.
#[test]
fn the_base_of_one_receiver_never_reaches_the_run_of_another() {
    let (mut app, a, b) = two();
    let (port_a, port_b) = (plug(&mut app, a), plug(&mut app, b));
    for id in [a, b] {
        app.receivers.select(id);
        let _ = app.entry_mut().spp_switch.set(true, true);
        let steps = app.entry_mut().spp_switch.set_method(true, true);
        assert!(matches!(steps[..], [SwitchStep::Change(_)]));
        let run = app.entry_mut().spp_switch.on_connect();
        app.entry_mut().do_spp_steps(run);
    }
    let mut cores = [port_thread(&port_a), port_thread(&port_b)];
    let (handle, feed, _) = fed();
    open(&mut app, a, handle);
    app.receivers.select(b);
    let start = Instant::now();
    let data = loop {
        assert!(start.elapsed() < WAIT, "no corrections");
        feed.send(message()).expect("fed");
        poll(&mut app);
        if let Ok(Command::Corrections(data)) = port_a.0.recv_timeout(RETRY)
            && !data.frames.is_empty()
        {
            break data;
        }
    };
    cores[0].push_base(data.connection, &data.frames);
    assert!(
        !port_b
            .0
            .try_iter()
            .any(|command| matches!(command, Command::Corrections(_))),
        "B got corrections"
    );
    let known = cores.map(|mut core| {
        let update = core.take_spp_update(Instant::now());
        update
            .and_then(|update| update.base)
            .is_some_and(|base| base.position_known)
    });
    assert_eq!(known, [true, false]);

    app.receivers.select(a);
    let _ = app.entry_mut().spp_switch.set_method(false, true);
    for (id, rtk) in [(b, true), (a, false)] {
        app.receivers.select(id);
        assert_eq!(app.entry().spp_switch.is_rtk(), rtk);
    }
}

// The actions of the view and of the left panel work on their own receiver; what was
// set is there again when that receiver is selected again.
#[test]
fn an_action_changes_only_the_receiver_that_it_is_for() {
    let (mut app, a, b) = two();
    let (handle_a, _feed_a, _) = fed();
    let (handle_b, _feed_b, _) = fed();
    open(&mut app, a, handle_a);
    open(&mut app, b, handle_b);
    app.receivers.select(a);
    let corrections = &mut app.entry_mut().corrections;
    corrections.set_gga(true);
    corrections.set_forward(true);
    corrections.long_range = true;
    app.receivers.show_base(a, false);
    app.do_corrections(Ask::Disconnect, Instant::now());
    assert!(!app.entry().corrections.is_open());
    // No field is filled, so nothing is asked of a caster.
    for ask in [Ask::GetList, Ask::Connect] {
        app.entry_mut().corrections.input_error = None;
        app.do_corrections(ask, Instant::now());
        assert!(app.entry().corrections.input_error.is_some());
    }

    app.receivers.select(b);
    let other = &app.entry().corrections;
    assert!(other.is_open() && other.input_error.is_none());
    assert!(!other.gga() && !other.forward() && !other.long_range && other.show_base);
    app.do_corrections(Ask::Disconnect, Instant::now());

    app.receivers.select(a);
    let first = &app.entry().corrections;
    assert!(first.gga() && first.forward() && first.long_range && !first.show_base);
    assert!(first.input_error.is_some());
}

#[test]
fn a_port_comes_and_goes_and_the_caster_stays() {
    let mut app = App::offline();
    let id = app.entry().id();
    let (handle, feed, _) = fed();
    open(&mut app, id, handle);
    feed.send(message()).expect("fed");
    let size = message().len() as u64;
    while app.entry().corrections.received.bytes != size {
        std::thread::yield_now();
        poll(&mut app);
    }
    let first = plug(&mut app, id);
    assert_eq!(corrections_at(&mut app, &first, &feed), message());
    // The port thread ends: the sender of its events goes.
    drop(first);
    poll(&mut app);
    assert!(!app.entry().has_session());
    assert!(!app.entry().corrections.has_port());
    assert_eq!(app.entry().corrections.state, State::Connected);
    let second = plug(&mut app, id);
    assert_eq!(corrections_at(&mut app, &second, &feed), message());
}

#[test]
fn a_receiver_with_a_caster_cannot_be_removed() {
    let (mut app, a, _) = two();
    let (handle, _feed, _) = fed();
    open(&mut app, a, handle);
    assert!(!app.receivers.can_remove(a));
    app.receivers.select(a);
    app.entry_mut().corrections.disconnect(Instant::now());
    assert!(app.receivers.can_remove(a));
}

// A connect of the port, as the left panel makes it, gives the port to the caster.
#[test]
fn a_port_that_is_attached_gets_the_corrections() {
    let mut app = App::offline();
    let id = app.entry().id();
    let (handle, feed, _) = fed();
    open(&mut app, id, handle);
    let (session, commands, events) = SessionHandle::fed();
    app.entry_mut().attach(session, "made-up port");
    let port = (commands, events);
    assert_eq!(corrections_at(&mut app, &port, &feed), message());
}

// The fix of the receiver reaches the caster through the polls of the program.
#[test]
fn a_fix_of_the_receiver_goes_to_its_caster() {
    let mut app = App::offline();
    // The thread of the caster takes the time of the clock, so the program does too.
    app.set_now = None;
    let (handle, _feed, written) = fed();
    app.entry_mut().corrections.open(handle);
    app.entry_mut().corrections.set_gga(true);
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < WAIT, "no position");
        app.entry_mut().model.live.pvt = Some(Latest {
            value: noon_pvt(),
            at: app.now(),
        });
        poll(&mut app);
        if let Ok(sentence) = written.recv_timeout(RETRY) {
            assert!(sentence.starts_with(b"$GPGGA,115959.75,"));
            break;
        }
    }
}

// The caster alone has no port: the window is still painted again, so that the plots
// and the ages move.
#[test]
fn a_connected_caster_alone_asks_for_new_frames() {
    let mut app = App::offline();
    let id = app.entry().id();
    let now = app.now();
    assert!(!app.receivers.poll(app.options, now).idle);
    let (handle, _feed, _) = fed();
    open(&mut app, id, handle);
    assert!(app.receivers.poll(app.options, now).idle);
}

#[test]
fn the_end_of_the_program_waits_for_no_caster_thread() {
    let mut app = App::offline();
    let id = app.entry().id();
    let (release, wait) = mpsc::channel::<()>();
    let connect = move || -> Result<Fed, rtklib2_stream::Error> {
        let _ = wait.recv_timeout(WAIT);
        Err(rtklib2_stream::Error::Io(
            std::io::ErrorKind::TimedOut.into(),
        ))
    };
    let handle = CasterHandle::spawn_with(connect, None, Box::new(|| {}));
    open(&mut app, id, handle.expect("a thread"));
    let start = Instant::now();
    drop(app);
    assert!(start.elapsed() < WAIT);
    drop(release);
}

// A new connection takes the end of the one before out of the status bar, which then
// tells the state of the port; another text stays.
#[test]
fn a_new_connection_clears_the_old_end_from_the_status() {
    let ended = "The corrections ended: made-up";
    for (port, before, after) in [
        (false, ended, "Not connected"),
        (true, ended, "Connected"),
        (false, "made-up status", "made-up status"),
    ] {
        let mut app = App::offline();
        let id = app.entry().id();
        app.entry_mut().model.status = before.to_owned();
        app.entry_mut().model.connected = port;
        let (handle, _feed, _) = fed();
        open(&mut app, id, handle);
        let start = Instant::now();
        while app.entry().corrections.state != State::Connected {
            assert!(start.elapsed() < WAIT);
            std::thread::yield_now();
            poll(&mut app);
        }
        assert_eq!(app.entry().model.status, after);
    }
}

#[cfg(debug_assertions)]
mod draw {
    use eframe::egui;
    use rtklib2_core::coord::EcefPosition;
    use rtklib2_core::sat::{Satellite, System};
    use rtklib2_formats::ntrip::{SourceTableEntry, parse_source_table};
    use rtklib2_formats::rtcm3::StationInfo;
    use rtklib2_formats::ubx::cfg::{AckOutcome, Layer, RawValue, ValGet, ValGetResult, keys};

    use super::super::View;
    use super::super::draw_tests::{
        Drawn, SCREEN, click, collect_text, frame_of, spoken, window_with_two_tracks,
    };
    use super::*;
    use crate::corrections::Secret;
    use crate::job::Job;
    use crate::map::path::on_ellipsoid;
    use crate::map::projection::{Camera, Projection};
    use crate::ntrip_session::{BaseSatellites, CasterData, CasterEvent};
    use crate::panels::map::{Base, base_line};
    use crate::session::{ReadRequest, Request, RequestOutcome, RequestReport, Tag};

    /// Draws the view Corrections for two frames in a window of `size` points.
    pub(super) fn view_of(app: &mut App, size: egui::Vec2) -> Drawn {
        app.view = View::Corrections;
        let ctx = app.ctx.clone();
        frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui));
        frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui))
    }

    /// [`view_of`] in a window that is high enough for the whole view.
    pub(super) fn view(app: &mut App) -> Drawn {
        view_of(app, egui::vec2(SCREEN.x, 4000.0))
    }

    /// A program with a filled form. The user and the password are made up.
    pub(super) fn filled() -> App {
        let mut app = App::offline();
        let form = &mut app.entry_mut().corrections.form;
        form.caster = "caster.example".to_owned();
        form.user = "user".to_owned();
        form.password = Secret("pw".to_owned());
        form.mountpoint = "MOUNT".to_owned();
        app
    }

    #[test]
    fn the_empty_view_draws_in_both_themes() {
        let mut app = App::offline();
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            app.ctx.set_theme(theme);
            let drawn = view(&mut app);
            for text in [
                "Corrections from an NTRIP caster",
                "Not connected",
                "Caster",
                "2101",
                "Mountpoint",
                "NTRIP sends the user name and the password without encryption.",
                "Get the list",
                "Connect",
                "Disconnect",
                "Send my position to the caster (GGA)",
                "Send the corrections to the receiver",
                "in a file of their own.",
            ] {
                assert!(drawn.has(text), "{text}:\n{}", drawn.text);
            }
        }
    }

    // The user stands in its own field and in no other drawn text; the password is
    // never drawn. The note of the view has the words "user name".
    #[test]
    fn the_user_is_drawn_only_in_its_field_and_the_password_never() {
        let mut app = filled();
        app.ctx.enable_accesskit();
        let check = |app: &mut App| {
            let drawn = view(app);
            assert!(drawn.has("caster.example"));
            assert!(!drawn.text.contains("pw"), "{}", drawn.text);
            let with_user: Vec<&str> = drawn
                .text
                .lines()
                .filter(|line| line.contains("user") && !line.contains("user name"))
                .collect();
            assert_eq!(with_user, ["user"], "{}", drawn.text);
            let status = &app.entry().model.status;
            assert!(
                !status.contains("user") && !status.contains("pw"),
                "{status}"
            );
        };
        check(&mut app);
        let (handle, _feed, _) = fed();
        app.entry_mut().corrections.open(handle);
        check(&mut app);
        let ended = CasterEvent::Ended {
            reason: "made-up reason".to_owned(),
            at: app.now(),
        };
        app.entry_mut().corrections.take(ended);
        check(&mut app);
    }

    #[test]
    fn a_click_on_a_row_changes_only_the_selected_receiver() {
        let mut app = with_table(vec![hidden_entry("ONE", "1")]);
        app.ctx.enable_accesskit();
        app.view = View::Corrections;
        let a = app.entry().id();
        let b = app.receivers.add_selected();
        app.receivers.select(a);
        view(&mut app);
        let at = spoken(&mut app, r"ONE\u{202e}");
        click(&mut app, at);
        assert_eq!(app.entry().corrections.form.mountpoint, "ONE\u{202e}");
        assert!(app.entry().corrections.gga());
        app.receivers.select(b);
        let other = &app.entry().corrections;
        assert!(other.form.mountpoint.is_empty() && !other.gga());
        assert!(!view(&mut app).has("ONE"));
        app.receivers.select(a);
        assert_eq!(app.entry().corrections.form.mountpoint, "ONE\u{202e}");
    }

    #[test]
    fn an_input_error_and_the_states_of_a_connection_are_drawn() {
        let mut app = filled();
        app.entry_mut().corrections.form.port = "x".to_owned();
        app.do_corrections(Ask::Connect, app.now());
        assert!(view(&mut app).has("Wrong port: \"x\""));

        let (handle, _feed, _) = fed();
        app.entry_mut().corrections.open(handle);
        assert!(view(&mut app).has("Connecting..."));
        let start = Instant::now();
        while app.entry().corrections.state != State::Connected {
            assert!(start.elapsed() < WAIT);
            std::thread::yield_now();
            poll(&mut app);
        }
        app.entry_mut().corrections.set_gga(true);
        app.entry_mut().corrections.set_forward(true);
        let drawn = view(&mut app);
        assert!(drawn.has("Connected, waiting for data"), "{}", drawn.text);
        assert!(drawn.has("Data rate (5 s): no data yet"));
        assert!(drawn.has("No position is sent: the receiver has no fix."));
        assert!(drawn.has("Nothing is sent: the receiver is not connected."));

        let now = app.now();
        app.entry_mut().corrections.take(data_at(now));
        let drawn = view(&mut app);
        assert!(drawn.has("Connected") && drawn.has("Last data 0.0 s ago"));
        assert!(drawn.has("Show the last") && drawn.has("10 min"));
        assert!(drawn.has("Data rate (5 s): "), "{}", drawn.text);
        app.set_now = Some(now + Duration::from_secs(4));
        let drawn = view(&mut app);
        assert!(drawn.has("Connected, no new data"), "{}", drawn.text);
        assert!(drawn.has("Last data 4.0 s ago"));
        app.entry_mut().corrections.take(CasterEvent::Ended {
            reason: "made-up reason".to_owned(),
            at: now + Duration::from_secs(5),
        });
        app.set_now = Some(now + Duration::from_secs(60));
        let drawn = view(&mut app);
        assert!(drawn.has("Ended: made-up reason"));
        assert!(drawn.has("Last data 5.0 s ago"), "{}", drawn.text);
    }

    /// A read of 10 bytes at `at`.
    pub(super) fn data_at(at: Instant) -> CasterEvent {
        let mut data = CasterData {
            bytes: 10,
            ..CasterData::default()
        };
        data.reads.push_back((at, 10));
        CasterEvent::Data(Box::new(data))
    }

    /// One event with all that a caster can send: a station with long texts, 30
    /// satellites of one system and messages of 20 numbers.
    fn full_data(at: Instant) -> CasterEvent {
        let mut station = StationInfo::default();
        station.position = EcefPosition::from_raw(on_ellipsoid([10.0, 20.0]));
        station.antenna_descriptor = "A-LONG-ANTENNA-TEXT-".repeat(8);
        station.receiver_type = "A-LONG-RECEIVER-TEXT-".repeat(8);
        let satellites = (1..=30)
            .map(|prn| Satellite::new(System::Gps, prn).expect("a satellite"))
            .collect();
        let mut data = CasterData {
            bytes: 9_000_000,
            station: Some(station),
            satellites: Some(BaseSatellites { satellites, at }),
            ..CasterData::default()
        };
        data.reads.push_back((at, 9_000_000));
        data.messages
            .extend((1001..1021).map(|number| (at, number)));
        CasterEvent::Data(Box::new(data))
    }

    // The narrowest window of the program, with a list of long texts and with all
    // parts of the view. A high window draws also what stands below the fold.
    #[test]
    fn nothing_is_wider_than_a_small_window_in_both_themes() {
        let long = "A-LONG-TEXT-OF-A-CASTER-".repeat(8);
        let mut app = with_table(vec![hidden_entry(&long, "1")]);
        let (handle, _feed, _) = fed();
        app.entry_mut().corrections.open(handle);
        let now = app.now();
        app.entry_mut()
            .corrections
            .take(CasterEvent::Connected(now));
        app.entry_mut().corrections.take(full_data(now));
        app.entry_mut().corrections.set_gga(true);
        app.entry_mut().corrections.set_forward(true);
        app.view = View::Corrections;
        for (theme, height) in [
            (egui::Theme::Dark, 500.0),
            (egui::Theme::Light, 500.0),
            (egui::Theme::Dark, 4000.0),
            (egui::Theme::Light, 4000.0),
        ] {
            app.ctx.set_theme(theme);
            let size = egui::vec2(800.0, height);
            let ctx = app.ctx.clone();
            let mut shapes = Vec::new();
            for _ in 0..3 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..egui::RawInput::default()
                };
                let mut output = ctx.run_ui(input, |ui| app.draw(ui));
                output.textures_delta.clear();
                shapes = output.shapes;
            }
            let mut drawn = String::new();
            for clipped in &shapes {
                collect_text(&clipped.shape, &mut drawn);
                if matches!(&clipped.shape, egui::Shape::Text(text) if text.galley.text().is_empty())
                {
                    continue;
                }
                let shown = clipped.shape.visual_bounding_rect();
                if shown.is_finite() {
                    let wide = shown.right() - size.x;
                    assert!(wide <= 0.5, "{height}: {wide}: {:?}", clipped.shape);
                }
            }
            if height > 1000.0 {
                for part in [
                    "Data rate (5 s): ",
                    "Messages over time",
                    "Since last",
                    "Base station",
                    "A-LONG-ANTENNA",
                    "GPS: 30 from the base",
                    "G30",
                ] {
                    assert!(drawn.contains(part), "{part}: {drawn}");
                }
            }
        }
    }

    #[test]
    fn the_view_of_a_recording_has_no_form() {
        let mut app = App::offline();
        app.open_recording(std::path::PathBuf::from("made-up.ubx"));
        let drawn = view(&mut app);
        assert!(drawn.has("This is a recording. There is no receiver to correct."));
        assert!(drawn.has("Select a connected receiver, or connect one."));
        assert!(!drawn.has("Get the list"));
    }

    /// A row of a list; `\u{202e}` stands before `name` in each text of the caster.
    fn hidden_entry(name: &str, nmea: &str) -> SourceTableEntry {
        let hidden = '\u{202e}';
        let line = format!(
            "STR;{name}{hidden};{hidden}City;{hidden}RTCM;{hidden}1004;2;{hidden}GPS;\
             {hidden}NET;{hidden}X;10.00;20.00;{nmea};0;gen;none;B;N;9600;\r\nENDSOURCETABLE\r\n"
        );
        let mut rows = parse_source_table(&line).expect("a row");
        rows.swap_remove(0)
    }

    fn with_table(rows: Vec<SourceTableEntry>) -> App {
        let mut app = filled();
        app.entry_mut()
            .corrections
            .read_list(Job::start("test", |_| Ok(rows), || {}));
        let start = Instant::now();
        while app.entry().corrections.is_busy() {
            assert!(start.elapsed() < WAIT);
            std::thread::yield_now();
            poll(&mut app);
        }
        app
    }

    #[test]
    fn the_list_shows_reading_error_and_empty_states() {
        let mut app = filled();
        let (release, wait) = mpsc::channel::<()>();
        let work = move |_: &_| {
            let _ = wait.recv_timeout(WAIT);
            Err("made-up \u{202e}reason".to_owned())
        };
        app.entry_mut()
            .corrections
            .read_list(Job::start("test", work, || {}));
        assert!(view(&mut app).has("Reading the list..."));
        release.send(()).expect("the work waits");
        let start = Instant::now();
        while app.entry().corrections.is_busy() {
            assert!(start.elapsed() < WAIT);
            std::thread::yield_now();
            poll(&mut app);
        }
        let drawn = view(&mut app);
        assert!(
            drawn.has(r"No list: made-up \u{202e}reason"),
            "{}",
            drawn.text
        );
        let mut app = with_table(Vec::new());
        assert!(view(&mut app).has("The caster lists no mountpoint."));
    }

    #[test]
    fn a_click_on_a_row_takes_its_mountpoint_and_shows_no_hidden_character() {
        let mut app = with_table(vec![hidden_entry("ONE", "1"), hidden_entry("TWO", "0")]);
        app.ctx.enable_accesskit();
        app.view = View::Corrections;
        let drawn = view(&mut app);
        for text in [
            "Mountpoint",
            "Format",
            "Systems",
            "Country",
            "Distance",
            "Wants position",
        ] {
            assert!(drawn.has(text), "{text}");
        }
        assert!(drawn.has(r"ONE\u{202e}") && drawn.has("yes") && drawn.has("no"));
        let at = spoken(&mut app, r"ONE\u{202e}");
        click(&mut app, at);
        assert_eq!(app.entry().corrections.form.mountpoint, "ONE\u{202e}");
        assert!(app.entry().corrections.gga());
        let drawn = view(&mut app);
        assert!(!drawn.text.contains('\u{202e}'), "{}", drawn.text);
        // The station texts and the end of a connection are escaped too.
        let mut station = StationInfo::default();
        station.antenna_descriptor = "ANT\u{200b}A".to_owned();
        station.receiver_type = "REC\u{2066}B".to_owned();
        let data = CasterData {
            station: Some(station),
            ..CasterData::default()
        };
        let event = CasterEvent::Data(Box::new(data));
        app.entry_mut().corrections.take(event);
        let drawn = view(&mut app);
        assert!(drawn.has("Base station") && drawn.has("Received"));
        assert!(drawn.has("not sent yet"), "{}", drawn.text);
        assert!(drawn.has(r"ANT\u{200b}A") && drawn.has(r"REC\u{2066}B"));
        assert!(!drawn.text.contains(['\u{200b}', '\u{2066}']));
        app.entry_mut().corrections.take(CasterEvent::Ended {
            reason: "no\u{2028}more".to_owned(),
            at: Instant::now(),
        });
        let drawn = view(&mut app);
        assert!(drawn.has(r"Ended: no\u{2028}more"), "{}", drawn.text);
        assert!(!drawn.text.contains('\u{2028}'));
    }

    #[test]
    fn the_pointer_on_a_row_shows_its_texts_with_escapes() {
        let mut app = with_table(vec![hidden_entry("ONE", "1")]);
        app.ctx.enable_accesskit();
        app.ctx.all_styles_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        app.view = View::Corrections;
        view(&mut app);
        let at = spoken(&mut app, r"ONE\u{202e}");
        let ctx = app.ctx.clone();
        let mut drawn = view(&mut app);
        for _ in 0..3 {
            let events = vec![egui::Event::PointerMoved(at)];
            drawn = frame_of(&ctx, SCREEN, events, |ui| app.draw(ui));
        }
        let hover = "\\u{202e}City\n\\u{202e}1004\n\\u{202e}NET";
        assert!(drawn.has(hover), "{}", drawn.text);
        assert!(!drawn.text.contains('\u{202e}'));
    }

    // The box follows a pick; a change of the user then stays over frames and polls
    // until the next pick.
    #[test]
    fn a_change_of_the_position_box_stays_until_the_next_pick() {
        let mut app = with_table(vec![hidden_entry("TWO", "0")]);
        app.ctx.enable_accesskit();
        app.view = View::Corrections;
        view(&mut app);
        let row = spoken(&mut app, r"TWO\u{202e}");
        click(&mut app, row);
        assert!(!app.entry().corrections.gga());
        view(&mut app);
        let position = spoken(&mut app, "Send my position to the caster (GGA)");
        click(&mut app, position);
        for _ in 0..3 {
            poll(&mut app);
            view(&mut app);
        }
        assert!(app.entry().corrections.gga());
        let row = spoken(&mut app, r"TWO\u{202e}");
        click(&mut app, row);
        assert!(!app.entry().corrections.gga());
    }

    #[test]
    fn only_the_rows_in_view_of_a_long_list_are_drawn() {
        let rows = (0..5000)
            .map(|i| hidden_entry(&format!("M{i:04}"), "0"))
            .collect();
        let mut app = with_table(rows);
        let drawn = view_of(&mut app, egui::vec2(800.0, 500.0));
        assert!(drawn.has("M0000"), "{}", drawn.text);
        assert!(!drawn.has("M0100") && !drawn.has("M4999"));
    }

    /// Gives the selected receiver a base station `east_deg` degrees east on the
    /// equator.
    fn give_base(app: &mut App, east_deg: f64) {
        let mut station = StationInfo::default();
        station.position = EcefPosition::from_raw(on_ellipsoid([east_deg, 0.0]));
        let data = CasterData {
            station: Some(station),
            ..CasterData::default()
        };
        let event = CasterEvent::Data(Box::new(data));
        app.entry_mut().corrections.take(event);
    }

    /// The map at the receiver, whose newest point is at 0.00001 deg north, 0 east.
    fn map_with_base(width_m: f64) -> App {
        let mut app = window_with_two_tracks();
        app.view = View::Map;
        // The map goes to the tracks in its first frames; then the camera is set.
        map_drawn(&mut app);
        app.map.camera = Some(Camera {
            lat: 0.0,
            lon: 0.09_f64.to_radians(),
            width_m,
        });
        // 1 deg of longitude is 111,319.49 m at the equator: 20 km.
        give_base(&mut app, 0.179_663);
        app
    }

    fn map_drawn(app: &mut App) -> Drawn {
        let ctx = app.ctx.clone();
        frame_of(&ctx, SCREEN, Vec::new(), |ui| app.draw(ui));
        frame_of(&ctx, SCREEN, Vec::new(), |ui| app.draw(ui))
    }

    #[test]
    fn the_map_names_the_base_and_its_box_takes_it_away() {
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let mut app = map_with_base(60_000.0);
            app.ctx.set_theme(theme);
            app.ctx.enable_accesskit();
            let drawn = map_drawn(&mut app);
            assert!(drawn.has("Base of Receiver 1"), "{}", drawn.text);
            assert!(drawn.has("Base station") && drawn.has("20.0 km"));
            let at = spoken(&mut app, "Show base station of Receiver 1");
            click(&mut app, at);
            assert!(!app.entry().corrections.show_base);
            let drawn = map_drawn(&mut app);
            assert!(!drawn.has("Base of Receiver 1"), "{}", drawn.text);
            assert!(drawn.has("Base station"));
        }
    }

    /// All shapes of a drawn map, with those of lists among them.
    fn map_shapes(app: &mut App) -> Vec<egui::Shape> {
        fn flat(shape: egui::Shape, out: &mut Vec<egui::Shape>) {
            match shape {
                egui::Shape::Vec(inner) => inner.into_iter().for_each(|one| flat(one, out)),
                one => out.push(one),
            }
        }
        map_drawn(app);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            ..egui::RawInput::default()
        };
        let ctx = app.ctx.clone();
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        let mut all = Vec::new();
        for clipped in output.shapes {
            flat(clipped.shape, &mut all);
        }
        all
    }

    /// The dashes of the line to a base station (6 points long, 1.5 wide) and the
    /// open triangles of its mark (2 wide).
    fn base_shapes(shapes: &[egui::Shape]) -> (usize, usize) {
        let dashes = shapes.iter().filter(|shape| {
            matches!(shape, egui::Shape::LineSegment { points, stroke }
                if stroke.width == 1.5 && points[0].distance(points[1]) <= 6.01)
        });
        let triangles = shapes.iter().filter(|shape| {
            matches!(shape, egui::Shape::Path(path)
                if path.closed && path.points.len() == 3 && path.stroke.width == 2.0
                    && path.fill == egui::Color32::TRANSPARENT)
        });
        (dashes.count(), triangles.count())
    }

    // In a view of 60 km both ends show; in one of 100 m, halfway, only the line does.
    #[test]
    fn the_drawn_map_has_the_line_and_the_mark_of_the_base() {
        for (width_m, mark) in [(60_000.0, 1), (100.0, 0)] {
            let mut app = map_with_base(width_m);
            let (dashes, triangles) = base_shapes(&map_shapes(&mut app));
            assert!(dashes >= 10, "{width_m}: {dashes}");
            assert_eq!(triangles, mark, "{width_m}");
            app.entry_mut().corrections.show_base = false;
            assert_eq!(base_shapes(&map_shapes(&mut app)), (0, 0), "{width_m}");
        }
    }

    // A place of 0, 0, 0 means that no message gave one.
    #[test]
    fn a_station_without_a_place_has_no_row_and_no_mark() {
        let mut app = map_with_base(60_000.0);
        let data = CasterData {
            station: Some(StationInfo::default()),
            ..CasterData::default()
        };
        let event = CasterEvent::Data(Box::new(data));
        app.entry_mut().corrections.take(event);
        let drawn = map_drawn(&mut app);
        assert!(
            !drawn.has("Base station") && !drawn.has("Base of"),
            "{}",
            drawn.text
        );
    }

    /// The line of a base 20 km east of the receiver, in a view of 800 x 600 points that
    /// is `width_m` wide at the receiver.
    fn line_of(width_m: f64, receiver: bool) -> (egui::Rect, Vec<egui::Shape>) {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let camera = Camera {
            lat: 0.0,
            lon: 0.0,
            width_m,
        };
        let base = Base {
            station: on_ellipsoid([0.179_663, 0.0]),
            receiver: receiver.then(|| on_ellipsoid([0.0, 0.0])),
            name: "Receiver 1".to_owned(),
        };
        let projection = Projection::new(camera, rect);
        let (color, rim) = (egui::Color32::RED, egui::Color32::WHITE);
        (rect, base_line(&projection, &base, color, rim))
    }

    // The base is 20 km away: in a view of 100 km the whole line shows, in one of
    // 100 m the line runs from the middle to the edge. Each dash is 6 points long and
    // lies in the view, so their number is bounded by the view.
    #[test]
    fn the_line_to_the_base_runs_to_the_edge_of_a_near_view() {
        for (width_m, reach) in [(100_000.0, 160.0), (100.0, 400.0)] {
            let (rect, shapes) = line_of(width_m, true);
            assert!(!shapes.is_empty(), "{width_m}");
            assert!(shapes.len() <= 2 * 400 / 10 + 4, "{}", shapes.len());
            let right = shapes
                .iter()
                .map(|shape| shape.visual_bounding_rect().right())
                .fold(0.0, f32::max);
            let far = right - rect.center().x;
            assert!((far - reach).abs() < 15.0, "{width_m}: {far}");
        }
        assert!(line_of(100_000.0, false).1.is_empty());
    }

    // While the satellites are drawn the map has no mark, so no base station either.
    #[test]
    fn the_base_is_not_drawn_with_the_satellites() {
        // Seen from so far that the satellites of the receiver can be drawn.
        let mut app = map_with_base(80_000_000.0);
        give_base(&mut app, 40.0);
        for shown in [false, true, false] {
            app.satellites.shown = shown;
            let drawn = map_drawn(&mut app);
            let base = drawn.has("Base of Receiver 1");
            assert_eq!(base, !shown, "{}", drawn.text);
        }
    }

    #[test]
    fn the_mark_of_the_base_says_how_far_it_is() {
        let mut app = map_with_base(60_000.0);
        let drawn = map_drawn(&mut app);
        assert!(drawn.has("Base of Receiver 1, 20.0 km"), "{}", drawn.text);
    }

    /// The words of the warning about the age limit of the receiver.
    const WARNING: &str = "The receiver does not use the corrections: its age limit for \
                           them (CFG-NAVSPG-CONSTR_DGNSSTO) is 0 s. This program does not \
                           change it. Set it with another program, such as u-center, for \
                           example to 60 s.";

    /// Gives the entry `id` a connected port, with the corrections going to it.
    fn forwarding(app: &mut App, id: ReceiverId) -> Port {
        let port = plug(app, id);
        let selected = app.receivers.selected().id();
        app.receivers.select(id);
        app.entry_mut().model.connected = true;
        app.entry_mut().corrections.set_forward(true);
        app.receivers.select(selected);
        port
    }

    /// The tags of the reads of the age limit that the port got since the last call.
    fn reads(port: &Port) -> Vec<Tag> {
        let wanted = Request::Read(ReadRequest {
            layer: Layer::Ram,
            keys: vec![keys::NAVSPG_CONSTR_DGNSSTO.id],
        });
        let queued = port.0.try_iter().filter_map(|command| match command {
            Command::Queue(tag, request) if request == wanted => Some(tag),
            _ => None,
        });
        queued.collect()
    }

    /// The receiver answers the read `tag` with `seconds`, and the program takes it.
    fn answer(app: &mut App, port: &Port, tag: Tag, seconds: u64) {
        let key = keys::NAVSPG_CONSTR_DGNSSTO;
        let raw = RawValue::new(key.kind.size(), seconds).expect("fits");
        let report = RequestReport {
            tag,
            class_id: None,
            outcome: RequestOutcome::Read(ValGetResult {
                answer: Some(ValGet {
                    layer: Layer::Ram,
                    position: 0,
                    items: vec![(key.id, raw)],
                }),
                outcome: AckOutcome::Acked,
            }),
            uncertain: false,
        };
        port.1.send(Event::Report(report)).expect("room");
        poll(app);
    }

    /// Draws two frames of the view in a window 800 points wide and gives the colour
    /// and the place of each drawn warning.
    fn warnings(app: &mut App) -> Vec<(egui::Color32, egui::Rect)> {
        fn take(shape: &egui::Shape, out: &mut Vec<(egui::Color32, egui::Rect)>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|one| take(one, out)),
                egui::Shape::Text(text) if text.galley.text() == WARNING => {
                    assert!(!text.galley.elided, "the whole text is drawn");
                    let color = text.galley.job.sections[0].format.color;
                    out.push((color, shape.visual_bounding_rect()));
                }
                _ => (),
            }
        }
        app.view = View::Corrections;
        let size = egui::vec2(800.0, 4000.0);
        let ctx = app.ctx.clone();
        let mut found = Vec::new();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.draw(ui));
            output.textures_delta.clear();
            found.clear();
            for clipped in &output.shapes {
                let mut here = Vec::new();
                take(&clipped.shape, &mut here);
                for (_, place) in &here {
                    assert!(clipped.clip_rect.expand(0.5).contains_rect(*place));
                    assert!(place.right() <= size.x, "{place:?}");
                }
                found.extend(here);
            }
        }
        found
    }

    #[test]
    fn the_warning_of_the_age_limit_comes_and_goes_in_both_themes() {
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let mut app = App::offline();
            app.ctx.set_theme(theme);
            let warn = app.ctx.style_of(theme).visuals.warn_fg_color;
            let id = app.entry().id();
            let port = forwarding(&mut app, id);
            poll(&mut app);
            let tags = reads(&port);
            assert_eq!(tags.len(), 1);
            assert!(warnings(&mut app).is_empty(), "no value yet");
            answer(&mut app, &port, tags[0], 0);
            let drawn = warnings(&mut app);
            assert_eq!(drawn.len(), 1, "{theme:?}");
            assert_eq!(drawn[0].0, warn, "{theme:?}");

            app.set_now = Some(app.now() + Duration::from_secs(30));
            poll(&mut app);
            let tags = reads(&port);
            assert_eq!(tags.len(), 1);
            assert_eq!(warnings(&mut app).len(), 1, "stays during the next read");
            answer(&mut app, &port, tags[0], 60);
            assert!(warnings(&mut app).is_empty(), "the value is 60");

            app.set_now = Some(app.now() + Duration::from_secs(30));
            poll(&mut app);
            let tags = reads(&port);
            answer(&mut app, &port, tags[0], 0);
            assert_eq!(warnings(&mut app).len(), 1);
            app.entry_mut().corrections.set_forward(false);
            poll(&mut app);
            assert!(warnings(&mut app).is_empty(), "the box is off");
        }
    }

    #[test]
    fn the_age_limit_of_one_receiver_is_not_that_of_another() {
        let (mut app, a, b) = two();
        let port_a = forwarding(&mut app, a);
        let port_b = plug(&mut app, b);
        app.entry_mut().model.connected = true;
        poll(&mut app);
        let tags = reads(&port_a);
        assert_eq!(tags.len(), 1);
        assert!(reads(&port_b).is_empty());
        answer(&mut app, &port_a, tags[0], 0);
        // B has its own box on, and is not asked yet: A's value is not B's.
        app.entry_mut().corrections.set_forward(true);
        assert!(warnings(&mut app).is_empty(), "B");
        app.receivers.select(a);
        assert_eq!(warnings(&mut app).len(), 1, "A");
    }
}
