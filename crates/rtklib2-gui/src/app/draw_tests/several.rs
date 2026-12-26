//! Tests of a window with several receivers. No port is opened: a connection is made of
//! channels that the test holds.

use std::collections::BTreeSet;
use std::sync::mpsc;

use eframe::egui::accesskit::Toggled;

use rtklib2_formats::ubx::cfg::{AckOutcome, ValGet, ValGetResult};

use super::names::open_places;
use super::*;
use crate::config_model::Keep;
use crate::config_text::Group;
use crate::layers::Source as ListSource;
use crate::panels::connection::{Action, ConnectionPanel};
use crate::panels::map::starts_text;
use crate::receivers::{PortSystem, RECEIVERS_MAX, ReceiverId};
use crate::session::{Request, RequestOutcome, RequestReport, ResetKind, SessionHandle};
use rtklib2_formats::ubx::cfg::keys;

/// The ends of a connection with no thread, as the test holds them.
type Ends = (mpsc::Receiver<Command>, mpsc::SyncSender<Event>);

/// Gives the selected entry such a connection on the port at `path`. The caller keeps
/// the ends in a value that is declared after the program.
fn connect(app: &mut App, path: &str) -> Ends {
    let (session, commands, events) = SessionHandle::fed();
    app.receivers.selected_mut().attach(session, path);
    let model = &mut app.receivers.selected_mut().model;
    model.begin_connect(path, TagIssuer::default(), &[]);
    model.apply(Event::Opened);
    (commands, events)
}

fn ids(app: &App) -> Vec<ReceiverId> {
    app.receivers.iter().map(|one| one.id()).collect()
}

fn names(app: &App) -> Vec<String> {
    let names = app.receivers.iter().map(|one| one.name().to_owned());
    names.collect()
}

/// A program with `count` receivers, the first one selected, after one frame.
fn with_receivers(count: usize) -> App {
    let mut app = App::offline();
    for _ in 1..count {
        app.receivers.add_selected();
    }
    let first = ids(&app)[0];
    app.receivers.select(first);
    map_frame(&mut app, Vec::new());
    app
}

/// Clicks the widget that a screen reader calls `label` and draws one more frame.
fn press_spoken(app: &mut App, label: &str) {
    let at = spoken(app, label);
    click(app, at);
    map_frame(app, Vec::new());
}

/// The texts of a frame in a window of `size`, each with its place.
fn texts_of(app: &mut App, size: egui::Vec2) -> Vec<(String, egui::Rect)> {
    clipped_of(app, size, Vec::new());
    let shapes = clipped_of(app, size, Vec::new());
    let placed = placed_texts(&shapes).into_iter();
    placed.map(|(text, rect, _)| (text, rect)).collect()
}

fn says(app: &mut App, wanted: &str) -> bool {
    texts_of(app, SCREEN).iter().any(|(t, _)| t == wanted)
}

#[test]
fn add_gives_the_next_number_up_to_eight() {
    let mut app = with_receivers(1);
    for number in 2..=RECEIVERS_MAX {
        press(&mut app, "Add");
        assert_eq!(names(&app).len(), number);
        assert_eq!(app.entry().name(), format!("Receiver {number}"));
    }
    press(&mut app, "Add");
    assert_eq!(names(&app).len(), RECEIVERS_MAX);
}

#[test]
fn a_name_is_cleaned_and_stays_unique() {
    let mut app = with_receivers(2);
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    let cases = [
        ("  Rover ", "Rover"),
        ("", "Rover"),
        ("abcdefghijklmnopqrstuvwxyz0123", "abcdefghijklmnopqrstuvwx"),
        ("a\nb", "ab"),
    ];
    for (typed, name) in cases {
        app.receivers.rename(second, typed);
        assert_eq!(names(&app)[1], name, "{typed:?}");
    }
    app.receivers.rename(second, "Rover");
    app.receivers.rename(first, "Rover");
    assert_eq!(names(&app), ["Rover (2)", "Rover"]);
}

#[test]
fn the_menu_renames_in_place_and_escape_leaves_the_name() {
    let pressed = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    for (key, name) in [(egui::Key::Escape, "Receiver 1"), (egui::Key::Enter, "x")] {
        let mut app = with_receivers(2);
        press_spoken(&mut app, "Menu of Receiver 1");
        press(&mut app, "Rename");
        map_frame(&mut app, Vec::new());
        map_frame(
            &mut app,
            vec![pressed(egui::Key::A, egui::Modifiers::COMMAND)],
        );
        map_frame(&mut app, vec![egui::Event::Text("x".to_owned())]);
        map_frame(&mut app, vec![pressed(key, egui::Modifiers::NONE)]);
        map_frame(&mut app, Vec::new());
        assert_eq!(names(&app)[0], name, "{key:?}");
    }
}

#[test]
fn another_port_keeps_the_entry_and_starts_new_tracks() {
    let mut app = window_with_two_tracks();
    let id = ids(&app)[0];
    app.receivers.rename(id, "Rover");
    app.entry_mut().model.connected = false;
    map_frame(&mut app, Vec::new());
    let look = |app: &mut App| {
        let tracks = &app.receivers.selected().model.tracks;
        let shown = app.layers.shown(tracks, &app.files, true, true);
        shown
            .iter()
            .map(|one| (one.name.to_owned(), one.mark))
            .collect::<Vec<_>>()
    };
    let before = look(&mut app);
    let ends = connect(&mut app, "/dev/other");
    map_frame(&mut app, Vec::new());
    assert_eq!(app.entry().name(), "Rover");
    assert!(app.entry().spp_switch.is_on());
    let tracks = app.entry().model.tracks.tracks().iter();
    assert_eq!(tracks.map(|track| track.points().count()).sum::<usize>(), 0);
    let point = TrackPoint::new(None, [6_378_137.0, 0.0, 0.0], SolutionKind::Single);
    for origin in [TrackOrigin::RAW, TrackOrigin::PROCESSED] {
        let tracks = &mut app.entry_mut().model.tracks;
        tracks.push(origin, point, test_now());
    }
    map_frame(&mut app, Vec::new());
    assert_eq!(look(&mut app), before);
    drop(ends);
}

#[test]
fn a_port_of_another_receiver_is_refused_before_a_thread() {
    let mut app = with_receivers(2);
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    app.receivers.rename(first, "Rover");
    let ends = connect(&mut app, MADE_UP_PORT);
    app.receivers.select(second);
    app.do_action(Action::Connect {
        path: MADE_UP_PORT.to_owned(),
        baud_rate: 38_400,
    });
    assert_eq!(app.entry().model.status, "This port is in use by Rover.");
    assert!(!app.entry().has_session());
    let rover = app.receivers.get(first).expect("Rover");
    assert!(!rover.model.status.contains("in use"));
    assert_eq!(
        app.receivers.port_user("/dev/other", PortSystem::HERE),
        None
    );
    drop(ends);
}

#[test]
fn the_paths_of_one_port_are_one() {
    let one = PortSystem::MacOs;
    assert!(one.same_port("/dev/tty.usb1", "/dev/cu.usb1"));
    assert!(!one.same_port("/dev/tty.usb1", "/dev/cu.usb2"));
    assert!(PortSystem::Windows.same_port("com3", r"\\.\COM3"));
    assert!(!PortSystem::Windows.same_port("COM3", "COM4"));
    assert!(!PortSystem::Other.same_port("com3", "COM3"));
}

#[cfg(unix)]
#[test]
fn a_link_and_its_device_are_one_port_on_linux() {
    let name = format!("rtklib2-gui-port-link-{}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).expect("a folder");
    let device = folder.join("device");
    let link = folder.join("link");
    std::fs::write(&device, b"").expect("a file");
    std::os::unix::fs::symlink(&device, &link).expect("a link");
    let [device, link] = [&device, &link].map(|path| path.to_str().expect("text"));
    assert!(PortSystem::Linux.same_port(device, link));
    std::fs::remove_dir_all(&folder).expect("removed");
}

#[test]
fn a_port_is_free_again_after_the_end_of_its_connection() {
    let mut app = with_receivers(2);
    let (commands, events) = connect(&mut app, MADE_UP_PORT);
    let user = |app: &App| {
        let found = app.receivers.port_user(MADE_UP_PORT, PortSystem::HERE);
        found.map(str::to_owned)
    };
    assert_eq!(user(&app).as_deref(), Some("Receiver 1"));
    let end = Event::Disconnected("Disconnected".to_owned());
    events.send(end).expect("sent");
    drop(events);
    app.receivers.poll(app.options, test_now());
    assert_eq!(user(&app), None);
    drop(commands);
}

/// Sends the answer of the receiver to every read that waits in `commands`.
fn answer_reads((commands, events): &Ends) -> usize {
    let mut count = 0;
    while let Ok(command) = commands.try_recv() {
        let Command::Queue(tag, Request::Read(read)) = command else {
            continue;
        };
        let answer = ValGet {
            layer: read.layer,
            position: 0,
            items: Vec::new(),
        };
        let report = RequestReport {
            tag,
            class_id: None,
            outcome: RequestOutcome::Read(ValGetResult {
                answer: Some(answer),
                outcome: AckOutcome::Acked,
            }),
            uncertain: false,
        };
        events.send(Event::Report(report)).expect("sent");
        count += 1;
    }
    count
}

#[test]
fn an_answer_goes_to_the_receiver_that_asked() {
    let mut app = with_receivers(2);
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    app.receivers.select(second);
    let ends = connect(&mut app, MADE_UP_PORT);
    app.view = View::Configuration;
    map_frame(&mut app, Vec::new());
    app.receivers.select(first);
    map_frame(&mut app, Vec::new());
    assert!(answer_reads(&ends) > 0);
    app.receivers.poll(app.options, test_now());
    let read = |id| {
        let entry = app.receivers.get(id).expect("an entry");
        entry.model.config.has_ram_read()
    };
    assert!(read(second));
    assert!(!read(first));
    drop(ends);
}

#[test]
fn the_dialog_names_its_receiver_and_ok_goes_to_it() {
    let mut app = with_receivers(2);
    let second = ids(&app)[1];
    let first_ends = connect(&mut app, "/dev/a");
    app.receivers.select(second);
    let second_ends = connect(&mut app, "/dev/b");
    app.receivers.rename(second, "Rover");
    app.view = View::Configuration;
    app.entry_mut().model.config.ask_reset(ResetKind::Restart);
    map_frame(&mut app, Vec::new());
    let title = "Rover: restart the receiver?".to_owned();
    assert!(says(&mut app, &title));
    while first_ends.0.try_recv().is_ok() {}
    while second_ends.0.try_recv().is_ok() {}
    press(&mut app, "Restart");
    assert!(second_ends.0.try_recv().is_ok());
    assert!(first_ends.0.try_recv().is_err());
    drop((first_ends, second_ends));
}

#[test]
fn remove_takes_the_receiver_of_its_menu() {
    let mut app = with_receivers(3);
    let [first, second, third] = [ids(&app)[0], ids(&app)[1], ids(&app)[2]];
    app.receivers.select(second);
    let ends = connect(&mut app, MADE_UP_PORT);
    map_frame(&mut app, Vec::new());
    // A connected receiver stays.
    press_spoken(&mut app, "Menu of Receiver 2");
    press(&mut app, "Remove");
    assert_eq!(ids(&app), [first, second, third]);
    map_frame(
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    press_spoken(&mut app, "Menu of Receiver 3");
    press(&mut app, "Remove");
    assert_eq!(ids(&app), [first, second]);
    assert_eq!(app.entry().id(), second);
    drop(ends);
}

#[test]
fn the_neighbour_of_a_removed_receiver_is_selected_and_its_points_go() {
    let mut app = window_with_two_tracks();
    let first = ids(&app)[0];
    app.receivers.add_selected();
    app.receivers.select(first);
    app.entry_mut().model.connected = false;
    open_places(&mut app, "removed", &[("kept.pos", 1.0, 1.0)]);
    let track = &app.entry().model.tracks.tracks()[0];
    let points = track.weak_points();
    map_frame(&mut app, Vec::new());
    press_spoken(&mut app, "Menu of Receiver 1");
    press(&mut app, "Remove");
    assert_eq!(names(&app), ["Receiver 2"]);
    assert_eq!(app.entry().name(), "Receiver 2");
    assert!(points.upgrade().is_none());
    assert_eq!(app.files.open_files().count(), 1, "the file stays");
    // The last one stays.
    press_spoken(&mut app, "Menu of Receiver 2");
    press(&mut app, "Remove");
    assert_eq!(names(&app), ["Receiver 2"]);
}

/// The names of the shown tracks of the map, in the order of their drawing.
fn map_order(app: &mut App) -> Vec<String> {
    map_frame(app, Vec::new());
    let sources: Vec<ListSource<'_>> = app
        .receivers
        .iter()
        .map(|one| ListSource {
            connected: one.model.connected,
            id: one.id(),
            names: one.names(),
            unweighted: "",
            tracks: &one.model.tracks,
            calculating: one.spp_switch.is_on(),
            selected: false,
        })
        .collect();
    let shown = app.layers.shown_all(&sources, &app.files, true);
    shown.iter().map(|one| one.name.to_owned()).collect()
}

#[test]
fn the_order_of_the_list_is_the_order_on_the_map() {
    let mut app = window_with_two_tracks();
    let second = app.receivers.add_selected();
    app.entry_mut().spp_switch.set(true, false);
    let point = TrackPoint::new(None, [6_378_137.0, 0.0, 0.0], SolutionKind::Single);
    for origin in [TrackOrigin::Raw(second), TrackOrigin::Processed(second)] {
        let tracks = &mut app.entry_mut().model.tracks;
        tracks.push(origin, point, test_now());
    }
    let block = |number| ["raw", "processed"].map(|part| format!("Receiver {number}, {part}"));
    open_places(&mut app, "list-order", &[("after.pos", 1.0, 1.0)]);
    let file = vec!["after.pos".to_owned()];
    let order = |first, second| [&block(first)[..], &block(second), &file].concat();
    assert_eq!(map_order(&mut app), order(1, 2));
    app.receivers.move_by(second, -1);
    assert_eq!(map_order(&mut app), order(2, 1));
}

/// The widest left panel, points.
const PANEL: f32 = 237.0;

#[test]
fn every_count_of_receivers_draws_in_every_view_theme_and_size() {
    for count in [1, 2, 4, RECEIVERS_MAX] {
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let mut app = with_receivers(count);
            app.ctx.set_theme(theme);
            let ends = connect(&mut app, MADE_UP_PORT);
            for size in [SCREEN, egui::vec2(800.0, 500.0)] {
                for (view, title) in View::ALL {
                    app.view = view;
                    let texts = texts_of(&mut app, size);
                    for wanted in ["Receivers", "Receiver 1", "waiting"] {
                        let found = texts.iter().any(|(t, _)| t == wanted);
                        assert!(found, "{count} {title}: {wanted}");
                    }
                    // The status bar runs over the whole window.
                    let above = texts.iter().filter(|(_, rect)| rect.top() < size.y - 30.0);
                    // The field of the recording file cuts a long name itself.
                    let left = above.filter(|(_, rect)| rect.left() < 100.0);
                    for (text, rect) in left.filter(|(text, _)| !text.starts_with("ubx_")) {
                        assert!(rect.right() <= PANEL, "{title}: {text} {rect:?}");
                    }
                }
            }
            app.view = View::Start;
            let tall = texts_of(&mut app, egui::vec2(1280.0, 2000.0));
            for name in names(&app) {
                assert!(tall.iter().any(|(t, _)| *t == name), "{count} {name}");
            }
            let off = tall.iter().filter(|(t, _)| t == "not connected").count();
            assert_eq!(off, count - 1, "{count}");
            drop(ends);
        }
    }
}

#[test]
fn views_of_two_receivers_keep_their_own_scroll() {
    let mut app = with_receivers(2);
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    for id in [first, second] {
        app.receivers.select(id);
        app.entry_mut().model.config = loaded().0;
    }
    app.receivers.select(first);
    app.view = View::Configuration;
    let size = egui::vec2(800.0, 500.0);
    let group = Group::Receiver.title();
    let top = |app: &mut App| {
        let texts = texts_of(app, size);
        let found = texts.iter().find(|(t, _)| t == group);
        found.map(|(_, rect)| rect.top())
    };
    let before = top(&mut app);
    let pointer = egui::Event::PointerMoved(egui::pos2(500.0, 300.0));
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -200.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    clipped_of(&mut app, size, vec![pointer, wheel]);
    for _ in 0..60 {
        clipped_of(&mut app, size, Vec::new());
    }
    clipped_of(&mut app, size, vec![egui::Event::PointerGone]);
    let scrolled = top(&mut app);
    assert_ne!(scrolled, before);
    app.receivers.select(second);
    assert_eq!(top(&mut app), before, "the second view starts at its top");
    app.receivers.select(first);
    assert_eq!(top(&mut app), scrolled, "the first view keeps its place");
}

#[test]
fn one_receiver_is_not_named_at_the_views_and_the_status() {
    let mut app = with_receivers(1);
    let ends = connect(&mut app, MADE_UP_PORT);
    for view in [View::Receiver, View::Signals, View::Configuration] {
        app.view = view;
        assert!(!says(&mut app, "Receiver"), "{view:?}");
    }
    assert!(says(&mut app, "Connected"));
    app.entry_mut().model.config.ask_reset(ResetKind::Restart);
    map_frame(&mut app, Vec::new());
    assert!(says(&mut app, "Restart the receiver?"));
    drop(ends);
}

#[test]
fn two_receivers_are_named_at_the_views_and_the_status() {
    let mut app = with_receivers(2);
    let ends = connect(&mut app, MADE_UP_PORT);
    app.view = View::Signals;
    assert!(says(&mut app, "Receiver"));
    assert!(says(&mut app, "Receiver 1: Connected"));
    app.view = View::Map;
    assert!(!says(&mut app, "Receiver"));
    drop(ends);
}

// The one place that shows a port path of a receiver that is not selected is the line of
// its failure under its name ("Cannot open <path>: ..."): the user chose that port. This
// connection has no failure, so no text holds the path.
#[test]
fn the_port_and_the_file_of_a_receiver_show_only_in_its_fields() {
    let mut app = with_receivers(2);
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    app.receivers.select(second);
    let ends = connect(&mut app, "/dev/secret-port");
    let file = Event::RecordingStarted(PathBuf::from("secret-file.ubx"));
    app.entry_mut().model.apply(file);
    app.receivers.select(first);
    let other = &app.receivers.get(second).expect("an entry").model;
    let debug = format!("{:?}{}", other.tracks.tracks(), app.entry().model.status);
    assert!(!debug.contains("secret"), "{debug}");
    for (view, title) in View::ALL {
        app.view = view;
        for (text, _) in texts_of(&mut app, SCREEN) {
            assert!(!text.contains("secret"), "{title}: {text}");
        }
    }
    drop(ends);
}

// The states that only a receiver with a session has, in the least window.
#[test]
fn the_states_of_a_second_receiver_list_are_whole() {
    let size = egui::vec2(800.0, 500.0);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let mut app = window_with_two_tracks();
        app.ctx.set_theme(theme);
        app.receivers.add_selected();
        let first = ids(&app)[0];
        app.receivers.select(first);
        let mut lost = pvt(3000, 0.0);
        lost.gnss_fix_ok = false;
        let lost = Event::Message(Decoded::NavPvt(Box::new(lost)), test_now());
        app.entry_mut().model.apply(lost);
        let error = rtklib2_core::Error::TooFewSatellites { used: 3 };
        let mut unsolved = update(1, vec![failed(3.0, error)], test_now());
        unsolved.store = gps_store();
        app.entry_mut().model.apply(Event::Spp(unsolved));
        let whole = |app: &mut App, wanted: &[&str]| {
            let texts = texts_of(app, size);
            for wanted in wanted {
                let found = texts.iter().filter(|(text, _)| text == wanted);
                let rects: Vec<egui::Rect> = found.map(|(_, rect)| *rect).collect();
                assert!(!rects.is_empty(), "{wanted} {theme:?}");
                for rect in rects {
                    assert!(rect.right() <= PANEL, "{wanted} {theme:?}: {rect:?}");
                }
            }
        };
        whole(&mut app, &["no fix", "no solution"]);
        let error = rtklib2_core::ephemeris::LiveNavigationError::InvalidTime;
        let stopped = vec![rtklib2_stream::session::SessionEvent::Stopped { error }];
        let stopped = Event::Spp(update(1, stopped, test_now()));
        app.entry_mut().model.apply(stopped);
        whole(&mut app, &["no fix", "stopped"]);
    }
}

#[test]
fn the_status_of_a_second_receiver_holds_no_path_port_or_place() {
    let mut app = window_with_two_tracks();
    app.receivers.add_selected();
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    let (_commands, events) = connect(&mut app, "/dev/secret-port");
    for message in [
        Decoded::NavPvt(Box::new(pvt(1000, 12.345678))),
        Decoded::NavHpPosLlh(hp(1000, 12.345678)),
    ] {
        app.entry_mut()
            .model
            .apply(Event::Message(message, test_now()));
    }
    app.receivers.select(first);
    map_frame(&mut app, Vec::new());
    press_spoken(&mut app, "Menu of Receiver 2");
    press(&mut app, "Copy latitude, longitude");
    let said = |app: &App| {
        let other = app.receivers.get(second).expect("an entry");
        format!("{:?} {:?}", other.model.status, other.error())
    };
    let copied = format!("{:?}", app.notice);
    let gone = Event::Disconnected("Disconnected: gone".to_owned());
    events.send(gone).expect("the program listens");
    // The end of the session drops its handle, which waits for this end.
    drop(events);
    app.receivers.poll(app.options, test_now());
    let ended = said(&app);
    assert!(copied.contains("Receiver 2 copied"), "{copied}");
    assert!(ended.contains("gone"), "{ended}");
    for text in [copied, ended] {
        assert!(
            !text.contains("secret") && !text.contains("12.34"),
            "{text}"
        );
    }
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// Opens **Rename** of the receiver `name` and types `x` in place of the name.
fn start_rename(app: &mut App, name: &str) {
    press_spoken(app, &format!("Menu of {name}"));
    press(app, "Rename");
    map_frame(app, Vec::new());
    map_frame(app, vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
    map_frame(app, vec![egui::Event::Text("x".to_owned())]);
}

fn selected_place(app: &App) -> usize {
    let id = app.entry().id();
    ids(app).iter().position(|one| *one == id).expect("listed")
}

#[test]
fn a_click_on_the_entry_below_takes_the_name_and_selects() {
    let mut app = with_receivers(2);
    start_rename(&mut app, "Receiver 1");
    press(&mut app, "Receiver 2");
    assert_eq!(names(&app), ["x", "Receiver 2"]);
    assert_eq!(selected_place(&app), 1);
}

#[test]
fn a_click_on_the_entry_above_takes_the_name_and_selects() {
    let mut app = with_receivers(2);
    let second = ids(&app)[1];
    app.receivers.select(second);
    start_rename(&mut app, "Receiver 2");
    press(&mut app, "Receiver 1");
    assert_eq!(names(&app), ["Receiver 1", "x"]);
    assert_eq!(selected_place(&app), 0);
}

#[test]
fn a_click_on_add_takes_the_name_and_adds() {
    let mut app = with_receivers(2);
    start_rename(&mut app, "Receiver 1");
    press(&mut app, "Add");
    assert_eq!(names(&app), ["x", "Receiver 2", "Receiver 3"]);
}

#[test]
fn a_click_on_a_box_of_another_receiver_takes_the_name_and_the_box() {
    let mut app = window_with_two_tracks();
    app.receivers.add_selected();
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    app.receivers.select(second);
    map_frame(&mut app, Vec::new());
    let shown = |app: &mut App| {
        let tracks = &app.receivers.get(first).expect("listed").model.tracks;
        app.layers.shown(tracks, &app.files, true, true).len()
    };
    let before = shown(&mut app);
    start_rename(&mut app, "Receiver 2");
    press_spoken(&mut app, "Show Raw");
    assert_eq!(names(&app)[1], "x");
    assert_eq!(shown(&mut app), before - 1);
}

#[test]
fn a_click_on_the_head_of_an_entry_selects_it() {
    let mut app = with_receivers(2);
    press(&mut app, "Receiver 2");
    assert_eq!(selected_place(&app), 1);
    assert_eq!(app.view, View::Start);
}

#[test]
fn a_double_click_on_the_head_of_an_entry_goes_to_its_position() {
    let mut app = window_with_two_tracks();
    app.receivers.add_selected();
    map_frame(&mut app, Vec::new());
    let at = place_of(&mut app, "Receiver 1");
    double_click(&mut app, at);
    assert_eq!(app.view, View::Map);
    assert_eq!(selected_place(&app), 0);
    assert!(camera_of(&app).width_m < 100.0);
}

/// A window on the Dashboard with two tracks; the boxes of the first `hidden` of them
/// are off.
fn two_tracks_with_hidden(hidden: usize) -> App {
    let mut app = window_with_two_tracks();
    // The map stands far from the tracks, so only a jump brings it to one.
    app.map.camera = map_window(10.0, 0.0, 1_000.0).map.camera;
    app.map.stay();
    app.view = View::Dashboard;
    map_frame(&mut app, Vec::new());
    let tracks = app.entry().model.tracks.tracks().iter();
    let mut origins: Vec<_> = tracks.map(|track| track.origin()).collect();
    origins.sort();
    for origin in origins.into_iter().take(hidden) {
        app.layers.hide(origin);
    }
    app
}

#[test]
fn go_to_of_an_entry_takes_a_position_whose_box_is_on() {
    let mut app = two_tracks_with_hidden(1);
    let at = place_of(&mut app, "Receiver 1");
    double_click(&mut app, at);
    assert!(app.view == View::Map);
    let camera = camera_of(&app);
    // The middle of the track of rtklib2; the one of the hidden track is at 0.5e-5 deg.
    assert!(looks_at(camera, 1e-5), "{camera:?}");
}

#[test]
fn go_to_of_an_entry_with_no_shown_position_does_nothing() {
    let mut app = two_tracks_with_hidden(2);
    let at = place_of(&mut app, "Receiver 1");
    double_click(&mut app, at);
    assert!(app.view == View::Dashboard);
    press_spoken(&mut app, "Menu of Receiver 1");
    assert!(is_off(&mut app, "Go to"));
    assert!(!is_off(&mut app, "Copy latitude, longitude"));
}

#[test]
fn the_choice_of_a_receiver_view_selects_the_receiver() {
    let mut app = with_receivers(2);
    app.view = View::Dashboard;
    map_frame(&mut app, Vec::new());
    // The box of the view is below the head of the entry; its text is the later one.
    let closed = texts_of(&mut app, SCREEN).into_iter();
    let box_text = closed
        .filter(|(text, _)| text == "Receiver 1")
        .map(|(_, rect)| rect)
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the box of the view");
    click(&mut app, box_text.center());
    map_frame(&mut app, Vec::new());
    let open = texts_of(&mut app, SCREEN).into_iter();
    let choice = open
        .filter(|(text, _)| text == "Receiver 2")
        .map(|(_, rect)| rect)
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the choice in the list");
    click(&mut app, choice.center());
    map_frame(&mut app, Vec::new());
    assert_eq!(selected_place(&app), 1);
}

#[test]
fn a_new_entry_takes_the_two_boxes_of_the_selected_one() {
    let mut app = with_receivers(1);
    let switch = &mut app.entry_mut().spp_switch;
    let boxes = (!switch.is_on(), !switch.is_weighted());
    switch.set(boxes.0, false);
    switch.set_weight(boxes.1, false);
    press(&mut app, "Add");
    assert_eq!(app.entry().name(), "Receiver 2");
    let switch = &app.entry().spp_switch;
    assert_eq!((switch.is_on(), switch.is_weighted()), boxes);
}

// The row of the selected receiver and the menu of one that is not selected: the
// status bar names whose place was copied for 5 seconds, and no status changes.
#[test]
fn a_copy_is_said_for_five_seconds_and_changes_no_status() {
    let mut app = window_with_two_tracks();
    app.receivers.add_selected();
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    let status = |app: &App| {
        [first, second].map(|id| app.receivers.get(id).expect("listed").model.status.clone())
    };
    let notice = "Latitude and longitude of Receiver 1 copied.";
    for (selected, menu) in [(first, "Menu of Raw"), (second, "Menu of Receiver 1")] {
        app.receivers.select(selected);
        app.set_now = Some(test_now());
        map_frame(&mut app, Vec::new());
        let before = status(&app);
        let bar = format!("Receiver {}: ", if selected == first { 1 } else { 2 });
        press_spoken(&mut app, menu);
        press(&mut app, "Copy latitude, longitude");
        for (after, said) in [(0, true), (4_999, true), (5_000, false)] {
            app.set_now = Some(test_now() + Duration::from_millis(after));
            assert_eq!(says(&mut app, notice), said, "{menu} {after} ms");
            let of_selected = texts_of(&mut app, SCREEN);
            let status_shown = of_selected.iter().any(|(t, _)| t.starts_with(&bar));
            assert_eq!(status_shown, !said, "{menu} {after} ms");
        }
        assert_eq!(status(&app), before, "{menu}");
    }
}

/// The boxes of the name, the state word and the button of the menu in the first line
/// of the only head.
fn first_line_of(app: &mut App, name: &str, state: &str) -> [egui::Rect; 3] {
    let texts = texts_of(app, SCREEN);
    let line = |wanted: &str| {
        let found = texts.iter().filter(|(text, _)| text == wanted);
        let upper = found.map(|(_, rect)| *rect);
        upper.min_by(|a, b| a.top().total_cmp(&b.top()))
    };
    [name, state, "..."].map(|text| line(text).unwrap_or_else(|| panic!("{text}")))
}

#[test]
fn a_long_name_is_cut_before_the_state_and_the_menu() {
    let name = "W".repeat(24);
    let mut app = with_receivers(1);
    let id = ids(&app)[0];
    app.receivers.rename(id, &name);
    let check = |app: &mut App, state: &str| {
        let [of_name, of_state, menu] = first_line_of(app, &name, state);
        assert!(of_name.right() <= of_state.left(), "{state}: {of_name:?}");
        assert!(of_state.right() <= menu.left(), "{state}: {of_state:?}");
        assert!(menu.right() <= PANEL, "{state}: {menu:?}");
        assert!(
            (of_name.center().y - of_state.center().y).abs() < 3.0,
            "{state}"
        );
    };
    check(&mut app, "not connected");
    let ends = connect(&mut app, MADE_UP_PORT);
    check(&mut app, "waiting");
    let message = |pvt| Event::Message(Decoded::NavPvt(Box::new(pvt)), test_now());
    for message in [
        message(pvt(1000, 0.0)),
        Event::Message(Decoded::NavHpPosLlh(hp(1000, 0.0)), test_now()),
    ] {
        app.entry_mut().model.apply(message);
    }
    check(&mut app, "live");
    let mut lost = pvt(3000, 0.0);
    lost.gnss_fix_ok = false;
    app.entry_mut().model.apply(message(lost));
    check(&mut app, "no fix");
    app.set_now = Some(test_now() + Duration::from_secs(600));
    check(&mut app, "no data for 10 min");
    app.ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let at = first_line_of(&mut app, &name, "no data for 10 min")[0].center();
    let shapes = clipped_of(&mut app, SCREEN, vec![egui::Event::PointerMoved(at)]);
    let later = clipped_of(&mut app, SCREEN, Vec::new());
    let shown = placed_texts(&shapes)
        .into_iter()
        .chain(placed_texts(&later));
    assert!(
        shown.filter(|(text, ..)| *text == name).count() > 2,
        "hover"
    );
    drop(ends);
}

/// Which of the rows of `raw` or `processed` of the receivers have their box ticked.
fn ticked(app: &App, of: fn(ReceiverId) -> TrackOrigin) -> Vec<bool> {
    let ids = ids(app).into_iter();
    ids.map(|id| app.layers.is_shown(of(id))).collect()
}

/// A program on the view Map with three connected receivers, and their connections.
fn three_on_the_map() -> (App, Vec<Ends>) {
    let mut app = App::offline();
    app.view = View::Map;
    let mut ends = Vec::new();
    for number in 0..3 {
        if number > 0 {
            app.receivers.add_selected();
        }
        ends.push(connect(&mut app, &format!("/dev/port{number}")));
    }
    map_frame(&mut app, Vec::new());
    (app, ends)
}

#[test]
fn the_box_of_all_receivers_takes_every_row() {
    let (mut app, _ends) = three_on_the_map();
    let second = ids(&app)[1];
    app.layers.hide(TrackOrigin::Raw(second));
    open_places(&mut app, "all-boxes", &[("kept.pos", 1.0, 1.0)]);
    let shown_files = map_order(&mut app);
    assert!(shown_files.contains(&"kept.pos".to_owned()));
    map_frame(&mut app, Vec::new());
    assert_eq!(toggled(&mut app, "raw"), Toggled::Mixed);
    // Mixed: all on. Then on: all off. Then off: all on.
    for on in [true, false, true] {
        press_spoken(&mut app, "raw");
        assert_eq!(ticked(&app, TrackOrigin::Raw), [on; 3]);
        assert_eq!(map_order(&mut app), shown_files, "{on}");
        let drawn = if on { Toggled::True } else { Toggled::False };
        assert_eq!(toggled(&mut app, "raw"), drawn);
    }
}

/// How the box that a screen reader calls `label` stands.
fn toggled(app: &mut App, label: &str) -> Toggled {
    app.ctx.enable_accesskit();
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("an update");
    let mut nodes = update.nodes.iter();
    let node = nodes.find(|(_, node)| node.label() == Some(label));
    node.and_then(|(_, node)| node.toggled()).expect("a box")
}

// Of two connected receivers one calculates already, and the third is not connected.
#[test]
fn processed_of_all_starts_the_calculation_where_it_is_off() {
    let (mut app, mut ends) = three_on_the_map();
    let [first, _, third] = [ids(&app)[0], ids(&app)[1], ids(&app)[2]];
    app.receivers.start_calculation(first);
    app.receivers.select(third);
    // Without the sender of its events the connection of the third has ended.
    let (commands, events) = ends.pop().expect("three");
    drop(events);
    let point = TrackPoint::new(None, [6_378_137.0, 0.0, 0.0], SolutionKind::Single);
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::RAW, point, test_now());
    app.receivers.poll(app.options, test_now());
    map_frame(&mut app, Vec::new());
    for (commands, _) in &ends {
        while commands.try_recv().is_ok() {}
    }
    // The handle that ended asked its thread to disconnect.
    while commands.try_recv().is_ok() {}
    let starts = |app: &mut App| {
        let (sources, _) = app.receivers.for_map();
        app.layers.all_boxes(&sources).expect("three").starts
    };
    assert_eq!(starts(&mut app), 1);
    let on = |app: &App, id| app.receivers.get(id).expect("an entry").spp_switch.is_on();
    assert!(!on(&app, third));
    press_spoken(&mut app, "processed");
    let sent =
        |commands: &mpsc::Receiver<Command>| -> Vec<Command> { commands.try_iter().collect() };
    assert_eq!(sent(&ends[0].0), []);
    let started = sent(&ends[1].0);
    assert!(
        matches!(started[..], [Command::StartSpp(_), Command::Queue(..)]),
        "{started:?}"
    );
    // The third one is switched on, and starts at its next connection.
    assert!(on(&app, third));
    assert_eq!(sent(&commands), []);
    assert_eq!(starts(&mut app), 0);
    // The second click hides only.
    press_spoken(&mut app, "processed");
    assert_eq!(ticked(&app, TrackOrigin::Processed), [false; 3]);
    for (commands, _) in &ends {
        assert_eq!(sent(commands), []);
    }
}

#[test]
fn the_hover_text_of_processed_of_all_says_what_starts() {
    let later = "A receiver that is not connected starts at its next Connect.";
    let two = "Starts the calculation for 2 receivers.";
    assert_eq!(starts_text(0, false), None);
    assert_eq!(starts_text(2, false).as_deref(), Some(two));
    assert_eq!(starts_text(0, true).as_deref(), Some(later));
    let one = format!("Starts the calculation for 1 receiver. {later}");
    assert_eq!(starts_text(1, true), Some(one));
}

#[test]
fn one_receiver_has_no_boxes_of_all() {
    let mut app = with_receivers(1);
    app.view = View::Map;
    assert!(!says(&mut app, "All receivers:"));
    app.receivers.add_selected();
    assert!(says(&mut app, "All receivers:"));
}

#[test]
fn the_head_of_the_map_wraps_and_keeps_every_button_whole() {
    let size = egui::vec2(800.0, 500.0);
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    for count in [2, RECEIVERS_MAX] {
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let mut app = with_receivers(count);
            app.ctx.set_theme(theme);
            app.view = View::Map;
            let _ends = connect(&mut app, MADE_UP_PORT);
            let seen = Event::Message(Decoded::NavSat(sat()), test_now());
            app.entry_mut().model.apply(seen);
            clipped_of(&mut app, size, Vec::new());
            let shapes = clipped_of(&mut app, size, Vec::new());
            let texts = placed_texts(&shapes);
            let head = [
                "Go to receiver",
                "Follow",
                "Show all",
                "Satellites",
                "Whole Earth",
                "Back",
                "+",
                "-",
                "All receivers:",
                "raw",
                "processed",
                "Show",
                "signal lines",
                "paths, 1 hour",
            ];
            let mut rows = BTreeSet::new();
            for wanted in head {
                assert_in_view(&texts, size, |text| text == wanted, wanted);
                let (_, rect, _) = texts.iter().find(|one| one.0 == wanted).expect("drawn");
                assert!(rect.right() <= window.right(), "{count} {wanted}");
                rows.insert(rect.center().y.round() as i32);
            }
            assert!(rows.len() > 1, "{count}: the row does not wrap");
        }
    }
}

#[test]
fn the_file_name_follows_the_name_of_the_receiver_until_it_is_edited() {
    let mut app = with_receivers(1);
    assert_eq!(app.connection.record_field(), "ubx_20260101_120000.ubx");
    app.receivers.add_selected();
    map_frame(&mut app, Vec::new());
    assert!(app.connection.record_field().starts_with("ubx_"));
    assert!(app.connection.record_field().ends_with("_Receiver_2.ubx"));
    let second = ids(&app)[1];
    app.receivers.rename(second, "Rover");
    map_frame(&mut app, Vec::new());
    assert!(app.connection.record_field().ends_with("_Rover.ubx"));
    app.receivers.rename(second, "\u{411}\u{430}\u{437}\u{430}");
    map_frame(&mut app, Vec::new());
    assert!(app.connection.record_field().ends_with("_2.ubx"));
    app.connection.edit_record_field("mine.ubx");
    app.receivers.rename(second, "Base");
    map_frame(&mut app, Vec::new());
    assert_eq!(app.connection.record_field(), "mine.ubx");
}

// A line between two groups stands between two texts of one line of the head row,
// never at its left edge.
#[test]
fn no_line_of_the_head_of_the_map_starts_with_a_separator() {
    let size = egui::vec2(800.0, 500.0);
    for count in [1, 2, RECEIVERS_MAX] {
        let mut app = with_receivers(count);
        app.view = View::Map;
        let _ends = connect(&mut app, MADE_UP_PORT);
        let seen = Event::Message(Decoded::NavSat(sat()), test_now());
        app.entry_mut().model.apply(seen);
        clipped_of(&mut app, size, Vec::new());
        let shapes = clipped_of(&mut app, size, Vec::new());
        let texts = placed_texts(&shapes);
        let of = |wanted: &str| texts.iter().find(|one| one.0 == wanted).expect("drawn").1;
        let head = of("Go to receiver").top()..of("paths, 1 hour").bottom();
        // The left edge of the view: the text of its first button stands inside it.
        let left = of("Go to receiver").left() - 16.0;
        let lines: Vec<egui::Pos2> = shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::LineSegment { points, .. } if points[0].x == points[1].x => {
                    Some(points[0].lerp(points[1], 0.5))
                }
                _ => None,
            })
            .filter(|middle| head.contains(&middle.y) && middle.x > left)
            .collect();
        assert!(!lines.is_empty(), "{count}");
        for line in lines {
            let before = texts.iter().any(|(_, rect, _)| {
                rect.right() < line.x
                    && (rect.center().y - line.y).abs() < 8.0
                    && rect.left() >= of("Go to receiver").left()
            });
            assert!(before, "{count}: {line:?}");
        }
    }
}

/// A window with two connections, the second receiver selected and no command waiting.
fn two_connected() -> (App, [Ends; 2]) {
    let mut app = with_receivers(2);
    let first_ends = connect(&mut app, "/dev/a");
    app.receivers.select(ids(&app)[1]);
    let second_ends = connect(&mut app, "/dev/b");
    map_frame(&mut app, Vec::new());
    while first_ends.0.try_recv().is_ok() {}
    while second_ends.0.try_recv().is_ok() {}
    (app, [first_ends, second_ends])
}

#[test]
fn the_port_list_names_the_receiver_that_has_a_port() {
    let mut app = with_receivers(2);
    app.connection = ConnectionPanel::offline(&["/dev/ttyACM0"]);
    let _ends = connect(&mut app, "/dev/ttyACM0");
    app.receivers.rename(ids(&app)[0], "Rover");
    app.receivers.select(ids(&app)[1]);
    map_frame(&mut app, Vec::new());
    map_frame(&mut app, Vec::new());
    let at = place_of(&mut app, "(pick a port)");
    click(&mut app, at);
    map_frame(&mut app, Vec::new());
    assert!(says(&mut app, "/dev/ttyACM0 (Rover)"));
}

#[test]
fn the_buttons_of_the_connection_act_on_the_selected_receiver() {
    let (mut app, [of_first, of_second]) = two_connected();
    let sent = |ends: &Ends| ends.0.try_iter().collect::<Vec<_>>();
    press(&mut app, "Record");
    assert!(matches!(sent(&of_second)[..], [Command::StartRecording(_)]));
    app.entry_mut().model.recording = Some("kept.ubx".into());
    map_frame(&mut app, Vec::new());
    press(&mut app, "Stop recording");
    assert!(matches!(sent(&of_second)[..], [Command::StopRecording]));
    press(&mut app, "Disconnect");
    assert!(matches!(sent(&of_second)[..], [Command::Disconnect]));
    assert!(sent(&of_first).is_empty());
}

#[test]
fn the_box_of_rtklib2_of_another_receiver_starts_its_calculation() {
    let (mut app, [of_first, of_second]) = two_connected();
    // The row of the first receiver is the one higher up; its box is left of the name.
    let rows = texts_of(&mut app, SCREEN).into_iter();
    let row = rows.filter(|(text, _)| text == "Processed");
    let row = row
        .map(|(_, rect)| rect.center().y)
        .fold(f32::MAX, f32::min);
    let at = egui::pos2(spoken(&mut app, "Show Processed").x, row);
    click(&mut app, at);
    map_frame(&mut app, Vec::new());
    let sent: Vec<Command> = of_first.0.try_iter().collect();
    let outputs = |command: &Command| matches!(command, Command::Queue(_, Request::MessagesOn(_)));
    let started = |command: &Command| matches!(command, Command::StartSpp(_));
    assert!(sent.iter().any(outputs) && sent.iter().any(started));
    assert!(of_second.0.try_recv().is_err());
}

#[test]
fn a_typed_value_of_one_receiver_never_goes_to_another() {
    let mut app = with_receivers(2);
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    let mut ends = Vec::new();
    for (id, path) in [(first, "/dev/a"), (second, "/dev/b")] {
        app.receivers.select(id);
        ends.push(connect(&mut app, path));
        app.entry_mut().model.config = loaded().0;
    }
    app.view = View::Configuration;
    app.receivers.select(first);
    // The lowest satellite angle stands in a group that is open; the fixture holds 10.
    let field = texts_of(&mut app, SCREEN).into_iter();
    let field = field.filter(|(text, _)| text == "10").map(|(_, rect)| rect);
    let field = field
        .collect::<Vec<_>>()
        .pop()
        .expect("the field of the angle")
        .center();
    click(&mut app, field);
    let all = egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    map_frame(&mut app, vec![all, egui::Event::Text("95x".to_owned())]);
    map_frame(&mut app, Vec::new());
    let angle = keys::NAVSPG_INFIL_MINELEV.id;
    assert!(app.entry().model.config.refused(angle).is_some());
    assert!(says(&mut app, "95x"));
    app.receivers.select(second);
    for _ in 0..3 {
        map_frame(&mut app, Vec::new());
    }
    assert!(!says(&mut app, "95x"));
    let config = &app.entry().model.config;
    assert!(config.changes().is_empty());
    assert_eq!(config.refused(angle), None);
    assert_eq!(config.edit_text(&keys::NAVSPG_INFIL_MINELEV), "10");
    drop(ends);
}

#[test]
fn a_change_of_the_receiver_sets_keep_back() {
    let mut app = with_receivers(2);
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    let choose = |app: &mut App| {
        app.entry_mut().model.config = loaded().0;
        app.entry_mut().model.config.set_keep(Keep::ForGood);
    };
    choose(&mut app);
    app.receivers.select(first);
    assert_eq!(app.entry().model.config.keep(), Keep::ForGood);
    app.receivers.select(second);
    app.receivers.select(first);
    assert_eq!(app.entry().model.config.keep(), Keep::PowerOff);
    choose(&mut app);
    app.receivers.add_selected();
    app.receivers.select(first);
    assert_eq!(app.entry().model.config.keep(), Keep::PowerOff);
}

/// An empty frame of `ctx`: what it says of the repaints of the frame before.
fn next_frame(ctx: &egui::Context) -> (Vec<egui::RepaintCause>, Duration) {
    let mut causes = Vec::new();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        causes = ui.ctx().repaint_causes();
    });
    output.textures_delta.clear();
    let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    (causes, delay)
}

// One frame calculates one spread, so the other row waits and the program asks for one
// more frame.
#[test]
fn a_row_that_waits_for_its_spread_asks_for_another_frame() {
    let mut app = with_receivers(2);
    for id in ids(&app) {
        app.receivers.select(id);
        for lat in [47.4_f64, 47.400_01] {
            let place = Geodetic::from_raw([lat.to_radians(), 8.5_f64.to_radians(), 0.0]);
            let place = geodetic_to_ecef(&place).into_array();
            let point = TrackPoint::new(None, place, SolutionKind::Single);
            let tracks = &mut app.entry_mut().model.tracks;
            tracks.push(TrackOrigin::Raw(id), point, test_now());
        }
    }
    map_frame(&mut app, Vec::new());
    let (causes, _) = next_frame(&app.ctx);
    let own = causes.iter().any(|cause| cause.file.ends_with("app.rs"));
    assert!(own, "{causes:?}");
}

// One poll takes at most one channel of events; the rest is taken at once, not after the
// wait of a window that is at rest.
#[test]
fn events_that_still_wait_ask_for_a_frame_at_once() {
    let mut app = App::offline();
    let (session, _commands, events) = SessionHandle::fed_with(4_000);
    app.receivers.selected_mut().attach(session, "/dev/x");
    for _ in 0..3_000 {
        events.send(Event::Opened).expect("room");
    }
    // A new context asks for frames of its own at the start.
    let ctx = app.ctx.clone();
    for _ in 0..3 {
        next_frame(&ctx);
    }
    assert!(next_frame(&ctx).1 > Duration::ZERO);
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {
        eframe::App::logic(&mut app, &ctx, &mut frame);
    });
    output.textures_delta.clear();
    let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert_eq!(delay, Duration::ZERO);
    // The sender goes first: the end of a connection reads until its channel closes.
    drop(events);
}

mod dialogs;
