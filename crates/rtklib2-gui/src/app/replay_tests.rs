//! Tests of a recording at the moment of the time bar in the window. All data is made
//! up or the public log.

use eframe::egui;
use rtklib2_core::time::Time;

use super::draw_tests::{MADE_UP_PORT, place_of};
use super::file_tests::open_and_read;
use super::time_tests::{
    HIGH, LOW, click_at, east_plot, frame_sized, hit, keys_hold_on_a_resting_pointer, live,
    midnight, open_files, pass, shown, slide, target_lat, texts_of,
};
use super::*;
use crate::layers::Position;
use crate::recording::tests::{LogFile, mixed_dated, stretch};
use crate::replay::Replay;
use crate::replay::tests::mixed;
use crate::session::SessionHandle;

/// The views of the selected receiver: all but Map and Plots.
const RECEIVER_VIEWS: [View; 7] = [
    View::Receiver,
    View::Signals,
    View::Dashboard,
    View::Device,
    View::Configuration,
    View::Messages,
    View::Rtklib2,
];

/// A program with the made-up recording open and selected, and its folder.
fn opened(test: &str) -> (App, LogFile) {
    let file = LogFile::new(test, &mixed_dated());
    let mut app = App::offline();
    open_and_read(&mut app, vec![file.path()]);
    (app, file)
}

fn replay(app: &App) -> &Replay {
    app.entry().replay().expect("a recording that was read")
}

/// Draws until the moment of the cursor is in the views.
pub(super) fn settle(app: &mut App) {
    let end = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        shown(app, HIGH);
        let ctx = app.ctx.clone();
        app.poll(&ctx);
        if !app.entry().replay().is_some_and(Replay::is_running) {
            break;
        }
        assert!(std::time::Instant::now() < end, "a moment is worked out");
        std::thread::sleep(Duration::from_millis(1));
    }
    shown(app, HIGH);
}

/// The time of each epoch of the selected recording.
fn epochs(app: &App) -> Vec<Time> {
    let timeline = app.entry().timeline().expect("epochs");
    let layer = timeline.layer();
    layer.times.iter().map(|&t| layer.midnight + t).collect()
}

fn at(app: &App, epochs: &[Time]) -> Option<usize> {
    let at = app.cursor.at()?;
    epochs.iter().position(|&epoch| (epoch - at).abs() < 0.001)
}

#[test]
fn the_slider_of_a_recording_goes_from_its_start_to_its_end() {
    let (mut app, _file) = opened("ends");
    // With both rows off the bar is there too.
    app.layers.set_all(Position::Raw, false);
    app.layers.set_all(Position::Processed, false);
    app.view = View::Device;
    let epochs = epochs(&app);
    assert_eq!(app.cursor.at(), None);
    slide(&mut app, 0.0);
    settle(&mut app);
    assert_eq!(at(&app, &epochs), Some(0));
    assert_eq!(replay(&app).shown().map(|(time, _)| time), Some(epochs[0]));
    slide(&mut app, 1.0);
    settle(&mut app);
    assert_eq!(at(&app, &epochs), Some(epochs.len() - 1));
    // A moment outside the recording becomes its start or its end.
    for (to, index) in [(-500.0, 0), (500.0, epochs.len() - 1)] {
        app.cursor.keep(epochs[index] + to);
        settle(&mut app);
        assert_eq!(at(&app, &epochs), Some(index), "{to}");
    }
}

#[test]
fn every_view_of_a_recording_has_the_bar_and_shows_the_moment() {
    let (mut app, _file) = opened("views-bar");
    let epochs = epochs(&app);
    for view in RECEIVER_VIEWS {
        app.view = view;
        app.cursor.live();
        settle(&mut app);
        assert!(app.bar.slider.is_some(), "{view:?}");
        let head = |app: &mut App| shown(app, HIGH).0;
        let end = head(&mut app);
        hit(&mut app, egui::Key::Space);
        assert!(app.cursor.playing(), "{view:?}");
        hit(&mut app, egui::Key::Space);
        assert!(!app.cursor.playing(), "{view:?}");
        app.cursor.keep(epochs[30]);
        settle(&mut app);
        let text = head(&mut app);
        let time = epochs[30].format(1);
        let (_, clock) = time.split_once(' ').expect("a clock");
        assert!(
            text.contains(&format!("recording, {clock} GPST")),
            "{view:?}"
        );
        assert!(text != end, "{view:?}");
    }
}

#[test]
fn the_views_of_a_moment_hold_its_values_and_the_words_of_a_moment() {
    let (mut app, _file) = opened("values");
    let epochs = epochs(&app);
    let total = app.entry().model.counts.total();
    app.view = View::Messages;
    app.cursor.keep(epochs[10]);
    settle(&mut app);
    let model = &app.entry().model;
    assert!(model.counts.total() < total / 10);
    assert!(model.spp.counts() != Default::default());
    let (view_time, now) = app.entry().times(app.now());
    assert_eq!(view_time, now);
    assert_eq!(
        model.live.pvt.as_ref().map(|pvt| pvt.is_stale(now)),
        Some(false)
    );
    let text = shown(&mut app, HIGH).0;
    assert!(text.contains("Recording: the values are those at the shown time"));
    // The first moment has no epoch of rtklib2, though the recording has them.
    app.view = View::Rtklib2;
    app.cursor.keep(epochs[0] - 1.0);
    settle(&mut app);
    let text = shown(&mut app, HIGH).0;
    assert!(!text.contains("Turn on raw measurements"), "{text}");
    // Back at the end.
    app.cursor.live();
    settle(&mut app);
    assert_eq!(app.entry().model.counts.total(), total);
    assert!(replay(&app).shown().is_none());
}

#[test]
fn a_live_receiver_keeps_its_range_and_its_views_have_no_bar() {
    let (mut app, _file) = opened("beside");
    let recording = app.entry().id();
    let epochs = epochs(&app);
    app.receivers.select(ReceiverId::FIRST);
    // Points of another day beside the recording.
    live(&mut app, 0.0, 11);
    app.view = View::Device;
    shown(&mut app, HIGH);
    frame_sized(&mut app, HIGH, Vec::new());
    assert!(app.bar.slider.is_none());
    hit(&mut app, egui::Key::Space);
    assert!(!app.cursor.playing());
    app.view = View::Map;
    slide(&mut app, 0.0);
    let start = app.cursor.at().expect("a moment");
    // The range of all layers, not that of the recording alone.
    assert!((start - epochs[0]).abs() > 1000.0);
    // Play over the recording ends at its last epoch, though a receiver is live.
    app.receivers.select(recording);
    app.cursor.keep(epochs[epochs.len() - 3]);
    settle(&mut app);
    hit(&mut app, egui::Key::Space);
    assert!(app.cursor.playing());
    pass(&mut app, 100);
    assert!(!app.cursor.playing());
    assert_eq!(at(&app, &epochs), Some(epochs.len() - 1));
    assert!(!shown(&mut app, HIGH).0.contains("\nLive\n"));
}

#[test]
fn follow_takes_the_position_of_the_recording_at_the_moment() {
    let (mut app, _file) = opened("follow");
    let epochs = epochs(&app);
    app.view = View::Map;
    shown(&mut app, HIGH);
    let follow = place_of(&mut app, "Follow");
    click_at(&mut app, follow);
    assert!(app.map.follows());
    for index in [20, 200] {
        app.cursor.keep(epochs[index]);
        settle(&mut app);
        // The made-up positions go north by 1e-6 deg each epoch.
        let lat = 35.8729 + 1e-6 * (index + 1) as f64;
        assert!(
            (target_lat(&app) - lat).abs() < 2e-7,
            "{}",
            target_lat(&app)
        );
    }
}

#[test]
fn play_of_a_recording_sends_nothing() {
    let file = LogFile::new("play-silent", &mixed_dated());
    let mut app = App::offline();
    let (session, commands, _events) = SessionHandle::fed();
    app.entry_mut().set_session(session);
    app.connected(MADE_UP_PORT, TagIssuer::default(), &[]);
    open_and_read(&mut app, vec![file.path()]);
    while commands.try_recv().is_ok() {}
    let id = app.entry().id();
    app.view = View::Map;
    slide(&mut app, 0.0);
    hit(&mut app, egui::Key::Space);
    for view in View::ALL.map(|(view, _)| view) {
        app.view = view;
        pass(&mut app, 3);
        settle(&mut app);
    }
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
        Action::OpenRecording(path),
        Action::Invalid("x".to_owned()),
    ];
    for action in actions {
        app.receivers.select(id);
        app.do_action(action);
        pass(&mut app, 1);
    }
    app.receivers.select(id);
    app.receivers.start_calculation(id);
    let steps = app.entry_mut().spp_switch.set(false, false);
    app.entry_mut().do_spp_steps(steps);
    assert!(commands.try_recv().is_err(), "a command went out");
}

#[test]
fn the_pointer_over_a_plot_asks_for_no_moment() {
    let (mut app, _file) = opened("plot-pointer");
    let epochs = epochs(&app);
    let numbers = |app: &App| -> Vec<u64> {
        let plots = app.entry().plots();
        plots.map(|(_, file)| file.number()).collect()
    };
    let before = numbers(&app);
    app.view = View::Plots;
    shown(&mut app, HIGH);
    let plot = east_plot(&mut app);
    let mut seen = std::collections::BTreeSet::new();
    for step in 0..100 {
        let to = plot + egui::vec2(step as f32 * 3.0, 0.0);
        frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(to)]);
        frame_sized(&mut app, HIGH, Vec::new());
        seen.extend(at(&app, &epochs));
    }
    assert!(seen.len() > 20, "{}", seen.len());
    assert!(replay(&app).started.is_empty());
    // A view of the recording asks once for each moment that it is given.
    app.view = View::Receiver;
    app.cursor.keep(epochs[50]);
    settle(&mut app);
    assert_eq!(replay(&app).started, [epochs[50]]);
    app.cursor.keep(epochs[100]);
    settle(&mut app);
    assert_eq!(replay(&app).started, [epochs[50], epochs[100]]);
    assert_eq!(numbers(&app), before);
}

#[test]
fn every_view_of_a_recording_draws_with_the_bar_at_each_moment() {
    let (mut app, _file) = opened("draw-bar");
    let epochs = epochs(&app);
    let ids = ["Double use of", "First use of", "Second use of"];
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        app.ctx.set_theme(theme);
        for index in [0, epochs.len() / 2, epochs.len() - 1] {
            app.cursor.keep(epochs[index]);
            for (view, title) in View::ALL {
                app.view = view;
                settle(&mut app);
                for size in [HIGH, LOW] {
                    let (text, shapes) = shown(&mut app, size);
                    for clash in ids {
                        assert!(!text.contains(clash), "{title} {size:?}");
                    }
                    let slider = app.bar.slider.as_ref().expect("a slider").rect;
                    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                    assert!(window.contains_rect(slider), "{title} {size:?}");
                    assert!(slider.width() > 200.0, "{title} {size:?}");
                    let play = texts_of(&shapes, "Play").expect("Play");
                    assert!(window.contains_rect(play), "{title} {size:?}");
                    if view == View::Map {
                        let map = app.map.rect().expect("a map");
                        assert!(map.bottom() <= slider.top(), "{size:?}");
                    }
                }
            }
        }
    }
}

// A recording of one epoch has nothing to choose, and no bar.
#[test]
fn a_recording_of_one_epoch_and_one_that_is_not_read_have_no_bar() {
    let file = LogFile::new("one-epoch", &stretch(100, 1));
    let mut app = App::offline();
    open_and_read(&mut app, vec![file.path()]);
    app.view = View::Device;
    shown(&mut app, HIGH);
    frame_sized(&mut app, HIGH, Vec::new());
    assert!(app.bar.slider.is_none());
    let waiting = LogFile::new("not-read", &stretch(100, 5));
    app.receivers.open_recording(waiting.path(), test_now());
    frame_sized(&mut app, HIGH, Vec::new());
    frame_sized(&mut app, HIGH, Vec::new());
    assert!(app.bar.slider.is_none());
}

// A file that another program writes on, or that is gone, is said in the entry.
#[test]
fn a_recording_whose_file_changed_says_so_in_its_entry() {
    let (mut app, file) = opened("changed-text");
    let epochs = epochs(&app);
    app.view = View::Device;
    std::fs::remove_file(file.path()).expect("removed");
    app.cursor.keep(epochs[30]);
    settle(&mut app);
    let text = shown(&mut app, HIGH).0;
    let said = "The file was changed, removed or cannot be read. Open it again.";
    // The text wraps in the left panel.
    assert!(text.replace('\n', " ").contains(said), "{text}");
}

#[test]
fn the_same_file_opened_twice_gives_two_recordings_with_their_own_moments() {
    let (mut app, file) = opened("twice");
    let first = app.entry().id();
    open_and_read(&mut app, vec![file.path()]);
    let second = app.entry().id();
    assert!(first != second);
    let epochs = epochs(&app);
    app.view = View::Device;
    for (id, index) in [(first, 40), (second, 200)] {
        app.receivers.select(id);
        app.cursor.keep(epochs[index]);
        settle(&mut app);
    }
    for (id, index) in [(first, 40), (second, 200)] {
        app.receivers.select(id);
        let time = replay(&app).shown().map(|(time, _)| time);
        assert_eq!(time, Some(epochs[index]));
    }
}

#[test]
fn a_recording_of_one_epoch_leaves_the_bar_and_the_moment_of_the_files() {
    let one = LogFile::new("one-beside", &stretch(100, 1));
    let mut app = App::offline();
    app.view = View::Map;
    open_files(&mut app, &[("day", &[0.0, 1.0, 2.0, 3.0])]);
    open_and_read(&mut app, vec![one.path()]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    slide(&mut app, 0.0);
    let kept = app.cursor.at();
    assert!(kept.is_some());
    shown(&mut app, HIGH);
    assert_eq!(app.cursor.at(), kept);
    assert!(app.bar.slider.is_some());
    app.view = View::Device;
    frame_sized(&mut app, HIGH, Vec::new());
    frame_sized(&mut app, HIGH, Vec::new());
    assert!(app.bar.slider.is_none());
    assert!(app.entry().replay().is_some_and(|r| r.started.is_empty()));
}

#[test]
fn the_satellites_of_the_map_are_those_of_the_moment() {
    let file = LogFile::new("map-moment", &mixed());
    let mut app = App::offline();
    open_and_read(&mut app, vec![file.path()]);
    let epochs = epochs(&app);
    app.view = View::Map;
    app.satellites.shown = false;
    app.cursor.keep(epochs[10]);
    settle(&mut app);
    assert!(replay(&app).started.is_empty());
    app.satellites.shown = true;
    for index in [10, 100] {
        app.cursor.keep(epochs[index]);
        settle(&mut app);
        let (view_time, _) = app.entry().times(app.now());
        let model = &app.entry().model;
        let time = model.satellites.time(view_time).expect("a time");
        assert!((time - epochs[index]).abs() < 0.02, "{index}");
        let sat = &model.live.sat.as_ref().expect("satellites").value;
        // The made-up signal strength goes by the number of the epoch.
        assert_eq!(usize::from(sat.satellites[0].cno_dbhz), (index + 1) % 50);
    }
}

/// A point near the left end of the first plot, where the earliest file is.
fn left_plot(app: &mut App) -> egui::Pos2 {
    let ctx = app.ctx.clone();
    let id = egui::Id::unique("time_plot_areas");
    ctx.data_mut(|data| data.remove::<Vec<egui::Rect>>(id));
    frame_sized(app, HIGH, Vec::new());
    let areas = ctx.data(|data| data.get_temp::<Vec<egui::Rect>>(id));
    let area = areas.expect("plots")[0];
    egui::pos2(area.left() + 3.0, area.center().y)
}

/// The moment has gone on from the first epoch of the selected recording, and Play
/// goes on.
fn assert_plays_at_the_start(app: &App) {
    let start = epochs(app)[0];
    let after = app.cursor.at().expect("a moment") - start;
    assert!((5.0..=30.0).contains(&after), "{after} s after the start");
    assert!(app.cursor.playing());
}

/// The view Plots with the recording selected and a file of an earlier day.
fn beside_an_earlier_file(test: &str) -> (App, LogFile) {
    let (mut app, file) = opened(test);
    let recording = app.entry().id();
    open_files(&mut app, &[("old", &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0])]);
    app.receivers.select(recording);
    app.view = View::Plots;
    shown(&mut app, HIGH);
    (app, file)
}

#[test]
fn play_after_a_click_on_an_earlier_file_runs_over_the_recording() {
    let (mut app, _file) = beside_an_earlier_file("play-click");
    let at = left_plot(&mut app);
    click_at(&mut app, at);
    let kept = app.cursor.at().expect("a moment");
    assert!(epochs(&app)[0] - kept > 86_400.0, "the moment of the file");
    frame_sized(&mut app, HIGH, vec![egui::Event::PointerGone]);
    hit(&mut app, egui::Key::Space);
    pass(&mut app, 10);
    assert_plays_at_the_start(&app);
}

#[test]
fn play_with_the_pointer_on_an_earlier_file_runs_over_the_recording() {
    let (mut app, _file) = beside_an_earlier_file("play-rest");
    let at = left_plot(&mut app);
    frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(at)]);
    shown(&mut app, HIGH);
    let pointed = app.cursor.at().expect("a moment");
    assert!(
        epochs(&app)[0] - pointed > 86_400.0,
        "the moment of the file"
    );
    hit(&mut app, egui::Key::Space);
    pass(&mut app, 10);
    assert_plays_at_the_start(&app);
}

#[test]
fn play_goes_to_a_later_recording_that_is_selected_while_it_runs() {
    let (mut app, _file) = opened("play-earlier");
    let earlier = app.entry().id();
    let later = LogFile::new("play-later", &stretch(100, 60));
    open_and_read(&mut app, vec![later.path()]);
    let later = app.entry().id();
    app.receivers.select(earlier);
    app.view = View::Plots;
    shown(&mut app, HIGH);
    hit(&mut app, egui::Key::Space);
    pass(&mut app, 10);
    assert!(app.cursor.playing());
    app.receivers.select(later);
    pass(&mut app, 10);
    assert_plays_at_the_start(&app);
}

#[test]
fn the_keys_hold_with_a_recording_while_the_pointer_rests_on_a_plot() {
    let (mut app, _file) = opened("keys-rest");
    let last = *epochs(&app).last().expect("epochs");
    keys_hold_on_a_resting_pointer(&mut app, last - midnight());
}

// A moment of a recording that no shown track has: no large mark, and the newest
// points of a live receiver are not drawn as if they were of the moment.
#[test]
fn a_moment_outside_all_shown_tracks_shows_no_large_mark() {
    let (mut app, _file) = opened("outside");
    let recording = app.entry().id();
    let epochs = epochs(&app);
    app.receivers.select(ReceiverId::FIRST);
    live(&mut app, 0.0, 11);
    app.receivers.select(recording);
    app.view = View::Map;
    shown(&mut app, HIGH);
    for origin in [
        TrackOrigin::Raw(recording),
        TrackOrigin::Processed(recording),
    ] {
        app.layers.hide(origin);
    }
    app.cursor.keep(epochs[20]);
    settle(&mut app);
    let (text, _) = shown(&mut app, HIGH);
    assert!(
        app.map.large.iter().all(Option::is_none),
        "{:?}",
        app.map.large
    );
    assert!(!app.map.large.is_empty());
    assert!(text.contains("not live"), "{text}");
}
