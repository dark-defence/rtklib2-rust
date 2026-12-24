//! Tests of a window with several receivers. No port is opened: a connection is made of
//! channels that the test holds.

use std::sync::mpsc;

use super::*;
use crate::panels::connection::Action;
use crate::receivers::{PortSystem, RECEIVERS_MAX, ReceiverId};
use crate::session::SessionHandle;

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
fn n1_add_gives_the_next_number_up_to_eight() {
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
fn n2_a_name_is_cleaned_and_stays_unique() {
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
fn n2_the_menu_renames_in_place_and_escape_leaves_the_name() {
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
fn n3_another_port_keeps_the_entry_and_starts_new_tracks() {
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
        tracks.push(origin, point, Instant::now());
    }
    map_frame(&mut app, Vec::new());
    assert_eq!(look(&mut app), before);
    drop(ends);
}

#[test]
fn n4_a_port_of_another_receiver_is_refused_before_a_thread() {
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
fn n4_the_paths_of_one_port_are_one() {
    let one = PortSystem::MacOs;
    assert!(one.same_port("/dev/tty.usb1", "/dev/cu.usb1"));
    assert!(!one.same_port("/dev/tty.usb1", "/dev/cu.usb2"));
    assert!(PortSystem::Windows.same_port("com3", r"\\.\COM3"));
    assert!(!PortSystem::Windows.same_port("COM3", "COM4"));
    assert!(!PortSystem::Other.same_port("com3", "COM3"));
}

#[cfg(unix)]
#[test]
fn n4_a_link_and_its_device_are_one_port_on_linux() {
    let name = format!("rtklib2-gui-n4-{}", std::process::id());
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
fn n5_a_port_is_free_again_after_the_end_of_its_connection() {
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
    app.receivers.poll(app.options, Instant::now());
    assert_eq!(user(&app), None);
    drop(commands);
}
