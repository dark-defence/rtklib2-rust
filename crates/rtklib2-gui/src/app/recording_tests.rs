//! Tests of a recording that is opened as an entry of the list. All data is made up or
//! the public log.

use eframe::egui;

use super::draw_tests::{MADE_UP_PORT, SCREEN, click, draw_every_view, place_of};
use super::file_tests::open_and_read;
use super::*;
use crate::config_base::ROVER;
use crate::config_model::card_tests::{ram, read};
use crate::receivers::RECEIVERS_MAX;
use crate::recording::tests::{LogFile, mixed_dated, stretch};
use crate::recording::{NO_TIME_TEXT, State, Unread};
use crate::session::SessionHandle;

/// A small and a large window.
const SIZES: [egui::Vec2; 2] = [SCREEN, egui::vec2(800.0, 500.0)];

/// A program with the recording of `bytes` open, and its folder.
pub(super) fn opened(test: &str, bytes: &[u8]) -> (App, LogFile) {
    let file = LogFile::new(test, bytes);
    let mut app = App::offline();
    open_and_read(&mut app, vec![file.path()]);
    (app, file)
}

/// The texts of a frame of the whole window of `size`, each with its place.
pub(super) fn texts(app: &mut App, size: egui::Vec2) -> Vec<(String, egui::Rect)> {
    let ctx = app.ctx.clone();
    let mut found = Vec::new();
    for _ in 0..3 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        found = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => {
                    let rect = text.visual_bounding_rect();
                    Some((text.galley.text().to_owned(), rect))
                }
                _ => None,
            })
            .collect();
    }
    found
}

pub(super) fn all(app: &mut App) -> String {
    let texts = texts(app, SCREEN).into_iter();
    texts.map(|(text, _)| text + "\n").collect()
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[test]
fn a_recording_is_an_entry_of_its_own_and_is_shown() {
    let file = LogFile::new("entry", &mixed_dated());
    for (view, after) in [
        (View::Start, View::Map),
        (View::Dashboard, View::Map),
        (View::Map, View::Map),
        (View::Plots, View::Plots),
    ] {
        let mut app = App::offline();
        app.view = view;
        open_and_read(&mut app, vec![file.path()]);
        assert_eq!(app.view, after, "{view:?}");
        assert_eq!(app.receivers.len(), 2);
        assert_eq!(app.entry().name(), "log.ubx");
        assert!(app.entry().recording().is_some());
        assert_eq!(app.files.rows().count(), 0);
    }
}

#[test]
fn the_left_panel_says_what_the_recording_holds() {
    let (mut app, _file) = opened("panel", &mixed_dated());
    let text = all(&mut app);
    has(
        &text,
        &[
            "Recording, 4 min",
            "Raw",
            "Processed",
            "GPST",
            "MB, ",
            "positions",
            "Make RINEX...",
            "Close",
            "Nothing is sent to a receiver",
        ],
    );
    for part in ["Turn on raw measurements in RAM", "\nConnect\n"] {
        assert!(!text.contains(part), "{part}: {text}");
    }
    let at = place_of(&mut app, "Make RINEX...");
    click(&mut app, at);
    has(&all(&mut app), &["Make RINEX files"]);
}

// The button of an opened recording sends nothing to a connected receiver.
#[test]
fn the_rinex_button_of_a_recording_sends_the_receiver_nothing() {
    let file = LogFile::new("button-sends", &stretch(100, 5));
    let mut app = App::offline();
    let (session, commands, _events) = SessionHandle::fed();
    app.entry_mut().set_session(session);
    app.connected(MADE_UP_PORT, TagIssuer::default(), &[]);
    open_and_read(&mut app, vec![file.path()]);
    // The poll of the version that a connection sends.
    while commands.try_recv().is_ok() {}
    let at = place_of(&mut app, "Make RINEX...");
    click(&mut app, at);
    has(&all(&mut app), &["Make RINEX files"]);
    assert!(
        commands.try_recv().is_err(),
        "a request went to the receiver"
    );
}

#[test]
fn the_views_of_a_recording_say_their_own_words() {
    let (mut app, _file) = opened("views", &mixed_dated());
    app.view = View::Configuration;
    has(
        &all(&mut app),
        &[RECORDING_CONFIG_TEXT, RECORDING_CONFIG_HINT],
    );
    app.view = View::Device;
    let device = all(&mut app);
    has(
        &device,
        &[
            "No MON-VER in this recording. The program asks for it at Connect",
            "No MON-RF in this recording",
        ],
    );
    app.view = View::Messages;
    let messages = all(&mut app);
    has(
        &messages,
        &["Recording: the values are those at the shown time"],
    );
    assert!(!messages.contains("Disconnected"), "{messages}");
    app.view = View::Rtklib2;
    let rtklib2 = all(&mut app);
    has(
        &rtklib2,
        &["Computed when the recording was opened, weight by signal strength on."],
    );
    for part in [
        "rtklib2 position",
        "Single point",
        "\nWeight by signal strength",
        "Restart",
    ] {
        assert!(!rtklib2.contains(part), "{part}: {rtklib2}");
    }
    app.view = View::Receiver;
    has(&all(&mut app), &["recording, ", "GPST"]);
}

// A recording has nobody to write to: its view Configuration has no control of the
// settings, and a press where each of them stands for a connection does nothing.
#[test]
fn the_configuration_of_a_recording_has_no_control_that_writes() {
    let controls = [
        "Read again",
        "Restart and reset",
        "Write",
        "Until power off",
        "Undo all",
        "Rover",
        "Base",
        "Undo",
    ];
    let file = LogFile::new("config", &stretch(100, 5));
    let mut app = App::offline();
    let (session, commands, _events) = SessionHandle::fed();
    app.entry_mut().set_session(session);
    app.connected(MADE_UP_PORT, TagIssuer::default(), &[]);
    app.entry_mut().model.config = read(&ram(2, 2, true)).0;
    app.entry_mut().model.config.set_mode(ROVER);
    app.view = View::Configuration;
    let places = controls.map(|label| (label, place_of(&mut app, label)));
    let connection = app.entry().id();
    open_and_read(&mut app, vec![file.path()]);
    let recording = app.entry().id();
    app.view = View::Configuration;
    let shown = texts(&mut app, SCREEN);
    for label in controls {
        assert!(shown.iter().all(|(text, _)| text != label), "{label}");
    }
    while commands.try_recv().is_ok() {}
    for (label, place) in places {
        app.receivers.select(recording);
        app.view = View::Configuration;
        click(&mut app, place);
        assert!(app.entry().model.config.confirm().is_none(), "{label}");
        assert!(app.entry_mut().model.take_outbox().is_empty(), "{label}");
        assert!(commands.try_recv().is_err(), "{label}");
    }
    app.receivers.select(connection);
    let config = &app.entry().model.config;
    assert!(config.confirm().is_none());
    assert!(config.is_changed(rtklib2_formats::ubx::cfg::keys::TMODE_MODE.id));
}

// What a recording lacks, no more can bring: its views say neither "yet" nor "now".
// The same views of a connection with no data say "yet".
#[test]
fn the_empty_views_of_a_recording_name_the_recording() {
    let (mut recording, _file) = opened("words", &stretch(100, 5));
    let mut connection = App::offline();
    let (session, _commands, _events) = SessionHandle::fed();
    connection.entry_mut().set_session(session);
    connection.connected(MADE_UP_PORT, TagIssuer::default(), &[]);
    let views: [(View, &[&str]); 6] = [
        (View::Receiver, &["NAV-SAT"]),
        (View::Signals, &["NAV-SIG"]),
        (View::Dashboard, &["used signal"]),
        (View::Device, &["MON-VER", "MON-RF"]),
        (View::Messages, &[]),
        (View::Rtklib2, &[]),
    ];
    for (view, missing) in views {
        recording.view = view;
        connection.view = view;
        let (read, live) = (all(&mut recording), all(&mut connection));
        for what in missing {
            has(&read, &[&format!("No {what} in this recording")]);
            has(&live, &[&format!("No {what} yet")]);
        }
        assert!(!read.contains(" yet"), "{view:?}: {read}");
        assert!(!read.contains("before now"), "{view:?}: {read}");
    }
    // A recording has its counts of messages at once.
    connection.view = View::Messages;
    has(&all(&mut connection), &["No data yet"]);
    recording.view = View::Dashboard;
    connection.view = View::Dashboard;
    has(&all(&mut recording), &["s before the shown time"]);
    has(&all(&mut connection), &["s before now"]);
}

// Without raw measurements there is no computed position, and the row says so.
#[test]
fn a_recording_without_raw_measurements_says_so() {
    let (mut app, _file) = opened("noraw", &stretch(100, 5));
    app.view = View::Rtklib2;
    has(&all(&mut app), &["No raw measurements in this recording."]);
    let text = all(&mut app);
    has(&text, &["no position"]);
}

#[test]
fn every_view_draws_in_both_themes_and_sizes() {
    let (mut ready, _file) = opened("draw", &mixed_dated());
    let poll = rtklib2_formats::ubx::Frame::poll(0x0a, 0x04).to_bytes();
    let (mut failed, _poll) = opened("drawfail", &poll);
    let waiting_file = LogFile::new("drawwait", &stretch(100, 5));
    let mut waiting = App::offline();
    waiting
        .receivers
        .open_recording(waiting_file.path(), test_now());
    for app in [&mut ready, &mut failed, &mut waiting] {
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            app.ctx.set_theme(theme);
            draw_every_view(app);
        }
    }
    has(&all(&mut failed), &[NO_TIME_TEXT, "Make RINEX...", "Close"]);
    // Before the first poll the file is not read.
    has(&all(&mut waiting), &["Waiting", "Cancel"]);
}

// The buttons of the block are whole in the small window, and no text lies over one.
#[test]
fn the_block_fits_both_windows() {
    let (mut app, _file) = opened("fit", &stretch(100, 8));
    app.view = View::Device;
    for size in SIZES {
        let found = texts(&mut app, size);
        for word in ["Make RINEX...", "Close"] {
            let places: Vec<_> = found.iter().filter(|(t, _)| t == word).collect();
            assert_eq!(places.len(), 1, "{word} {size:?}");
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            assert!(screen.contains_rect(places[0].1), "{word} {size:?}");
            let others = found.iter().filter(|(t, _)| t != word);
            let over: Vec<_> = others.filter(|(_, r)| r.intersects(places[0].1)).collect();
            assert!(over.is_empty(), "{word} {size:?}: {over:?}");
        }
    }
}

// A log whose time jumps says which stretch is shown and how much is left out.
#[test]
fn the_block_says_that_time_jumps() {
    let bytes = [stretch(100, 3), stretch(200_000, 8)].concat();
    let (mut app, _file) = opened("jumps", &bytes);
    let text = all(&mut app);
    has(
        &text,
        &["Time jumps in this recording.", "3 epochs left out."],
    );
}

// Nothing that the user can do at a recording sends a byte: not to itself, not to a
// connected receiver and not to another entry.
#[test]
fn nothing_is_sent_from_a_recording() {
    let file = LogFile::new("silent", &mixed_dated());
    let mut app = App::offline();
    let (session, commands, _events) = SessionHandle::fed();
    app.entry_mut().set_session(session);
    app.connected(MADE_UP_PORT, TagIssuer::default(), &[]);
    open_and_read(&mut app, vec![file.path()]);
    for view in View::ALL.map(|(view, _)| view) {
        app.view = view;
        draw_every_view(&mut app);
    }
    let id = app.entry().id();
    // A box of all receivers never starts a calculation here and names no receiver to start.
    let (sources, _) = app.receivers.for_map();
    let source = sources
        .iter()
        .find(|one| one.id == id)
        .expect("the recording");
    assert!(source.calculating && !source.connected);
    // Every action that the window can ask for.
    let path = file.path();
    let actions = [
        Action::Connect {
            path: MADE_UP_PORT.to_owned(),
            baud_rate: 115_200,
        },
        Action::Disconnect,
        Action::StartRecording(path.clone()),
        Action::StopRecording,
        Action::MakeRinex,
        Action::OpenRecording(path.clone()),
        Action::Invalid("x".to_owned()),
    ];
    for action in actions {
        // A new kind of action must be added to the list above.
        match &action {
            Action::Connect { .. }
            | Action::Disconnect
            | Action::StartRecording(_)
            | Action::StopRecording
            | Action::MakeRinex
            | Action::OpenRecording(_)
            | Action::Invalid(_) => {}
        }
        app.receivers.select(id);
        app.do_action(action);
    }
    app.receivers.select(id);
    app.receivers.start_calculation(id);
    let steps = app.entry_mut().spp_switch.set(false, false);
    app.entry_mut().do_spp_steps(steps);
    assert!(!app.entry().has_session());
    assert!(commands.try_recv().is_err(), "a command went out");
    // A recording asks for no frames.
    let options = app.options;
    let polled = app.entry_mut().poll(options, test_now());
    assert!(!polled.idle && !polled.more);
}

#[test]
fn a_full_list_takes_no_recording_and_the_last_close_leaves_a_receiver() {
    let file = LogFile::new("full", &stretch(100, 5));
    let mut app = App::offline();
    for _ in 1..RECEIVERS_MAX {
        app.receivers.add_selected();
    }
    open_and_read(&mut app, vec![file.path()]);
    assert_eq!(app.receivers.len(), RECEIVERS_MAX);
    has(&all(&mut app), &[FULL_TEXT]);

    let (mut app, _file) = opened("last", &stretch(100, 5));
    let first = ReceiverId::FIRST;
    app.receivers.remove(first);
    assert_eq!(app.receivers.len(), 1);
    let recording = app.entry().id();
    app.receivers.remove(recording);
    assert_eq!(app.receivers.len(), 1);
    assert!(app.entry().recording().is_none());
    assert_eq!(app.entry().name(), "Receiver 2");
}

// The second recording waits for the first, and Cancel or Close stops the reading.
#[test]
fn recordings_are_read_one_at_a_time_and_can_be_closed() {
    let first = LogFile::new("one", &mixed_dated());
    let second = LogFile::new("two", &stretch(100, 5));
    let mut app = App::offline();
    for file in [&first, &second] {
        app.receivers.open_recording(file.path(), test_now());
    }
    let ctx = app.ctx.clone();
    app.poll(&ctx);
    let states: Vec<bool> = app
        .receivers
        .iter()
        .filter_map(|one| one.recording().map(|r| r.is_reading()))
        .collect();
    assert_eq!(states, [true, false]);
    assert_eq!(app.entry().name(), "log.ubx (2)");
    let reading = app.receivers.iter().nth(1).expect("the first").id();
    app.receivers.remove(reading);
    open_and_read(&mut app, Vec::new());
    assert_eq!(app.receivers.len(), 2);
    let state = &app.entry().recording().expect("the second").state;
    assert!(matches!(state, State::Ready(_)));
    let gone = LogFile::new("gone", b"");
    let path = gone.path();
    drop(gone);
    app.receivers.open_recording(path, test_now());
    open_and_read(&mut app, Vec::new());
    let state = &app.entry().recording().expect("the third").state;
    assert!(matches!(state, State::Failed(Unread::Text(_))));
}

// What a connection gives goes to its entry alone.
#[test]
fn the_events_of_a_receiver_do_not_reach_a_recording() {
    let file = LogFile::new("apart", &stretch(100, 5));
    let mut app = App::offline();
    let (session, _commands, events) = SessionHandle::fed();
    app.entry_mut().set_session(session);
    app.connected(MADE_UP_PORT, TagIssuer::default(), &[]);
    open_and_read(&mut app, vec![file.path()]);
    let counted = app.entry().model.counts.total();
    let message = Event::SendFailed("made up".to_owned());
    events.send(message).expect("room");
    let ctx = app.ctx.clone();
    app.poll(&ctx);
    assert_eq!(app.entry().model.counts.total(), counted);
    assert_eq!(app.entry().model.status, "Nothing is sent to a receiver");
}

#[test]
fn the_plots_take_the_two_tracks_of_a_recording() {
    let (mut app, _file) = opened("plots", &mixed_dated());
    app.view = View::Plots;
    // The head of the table breaks a name before the word of its track.
    has(&all(&mut app), &["log.ubx, raw", "log.ubx,\nprocessed"]);
    let id = app.entry().id();
    app.receivers.rename(id, "Walk");
    has(&all(&mut app), &["Walk, raw", "Walk,\nprocessed"]);
    app.receivers.remove(id);
    let text = all(&mut app);
    assert!(!text.contains("Walk, raw"), "{text}");
}

// The strips have little room: a long name is cut, and the word that tells which track
// it is stays whole.
#[test]
fn a_cut_name_of_a_strip_keeps_the_word_of_its_track() {
    let (mut app, _file) = opened("plot-words", &mixed_dated());
    app.view = View::Plots;
    let id = app.entry().id();
    app.receivers
        .rename(id, "A very long name of the recording of a long walk");
    for size in SIZES {
        let found = texts(&mut app, size);
        for word in ["raw", "processed"] {
            let tail = format!(", {word}");
            let cut = |text: &str| text.contains("...") && text.ends_with(&tail);
            assert!(
                found.iter().any(|(text, _)| cut(text)),
                "{size:?} {word}: {found:?}"
            );
        }
    }
}

// The last recording of a receiver can be opened from its line.
#[test]
fn the_button_of_the_last_recording_opens_it() {
    let file = LogFile::new("again", &stretch(100, 5));
    let mut app = App::offline();
    let (session, _commands, events) = SessionHandle::fed();
    app.entry_mut().set_session(session);
    app.connected(MADE_UP_PORT, TagIssuer::default(), &[]);
    let path = file.path();
    let stopped = Event::RecordingStopped { path, bytes: 1000 };
    events.send(stopped).expect("room");
    let ctx = app.ctx.clone();
    app.poll(&ctx);
    app.view = View::Dashboard;
    let at = place_of(&mut app, "Open");
    click(&mut app, at);
    assert!(app.entry().recording().is_some());
}

// A recording is a layer of the time bar, but it is not live.
#[test]
fn a_recording_has_a_time_bar_without_live() {
    let (mut app, _file) = opened("bar", &mixed_dated());
    app.view = View::Map;
    let text = all(&mut app);
    assert!(app.bar.slider.is_some(), "{text}");
    assert!(text.contains(" GPST\n"), "{text}");
    assert!(!text.contains("\nLive\n"), "{text}");
}
