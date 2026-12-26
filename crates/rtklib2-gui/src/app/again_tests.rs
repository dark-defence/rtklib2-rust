//! Tests of the second computation of a recording, without the weight by signal
//! strength. All data is made up or the public log.

use std::time::Instant;

use eframe::egui;
use rtklib2_formats::ubx::{Frame, FrameReader};
use rtklib2_stream::session::UbxSppSession;

use super::draw_tests::{SCREEN, click, click_spoken, place_of};
use super::file_tests::open_and_read;
use super::*;
use crate::intake::tests::LOG;
use crate::layers::UNWEIGHTED_WORD;
use crate::live_spp::spp_options;
use crate::message::Decoded;
use crate::panels::receivers::AGAIN_TEXT;
use crate::panels::rtklib2::UNWEIGHTED_TEXT;
use crate::receivers::RECEIVERS_MAX;
use crate::recording::tests::{LogFile, Points, history, mixed_dated, points, stretch};
use crate::recording::{Again, CHANGED_TEXT};
use crate::recording_clock::{RecordingClock, Tick};
use crate::track::{TrackPoint, solution_points};

/// A program with the recording of `bytes` open and selected, and its folder.
fn opened(test: &str, bytes: &[u8]) -> (App, LogFile) {
    let file = LogFile::new(test, bytes);
    let mut app = App::offline();
    open_and_read(&mut app, vec![file.path()]);
    (app, file)
}

/// The texts of a frame of the whole window of `size`, each with its place.
fn texts(app: &mut App, size: egui::Vec2) -> Vec<(String, egui::Rect)> {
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

fn all(app: &mut App) -> String {
    let texts = texts(app, SCREEN).into_iter();
    texts.map(|(text, _)| text + "\n").collect()
}

fn id(app: &App) -> ReceiverId {
    app.entry().id()
}

fn again(app: &App) -> &Again {
    &app.entry().recording().expect("a recording").again
}

/// Takes what the program has, as long as a second computation waits or runs.
fn finish(app: &mut App) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let ctx = app.ctx.clone();
        app.poll(&ctx);
        let busy = app.receivers.iter().any(|one| {
            let recording = one.recording();
            recording.is_some_and(|recording| {
                recording.is_waiting()
                    || recording.is_reading()
                    || matches!(recording.again, Again::Waiting | Again::Running(_))
            })
        });
        if !busy {
            break;
        }
        assert!(Instant::now() < end, "a computation runs");
        std::thread::sleep(Duration::from_millis(1));
    }
    texts(app, SCREEN);
}

fn unweighted(app: &App) -> Points {
    points(&app.entry().model, TrackOrigin::Unweighted(id(app)))
}

fn processed(app: &App) -> Points {
    points(&app.entry().model, TrackOrigin::Processed(id(app)))
}

fn compute(app: &mut App) {
    let at = place_of(app, AGAIN_TEXT);
    click(app, at);
    finish(app);
}

/// Turns the wheel over the left panel of a window of `size`, down to its end.
fn scroll_left_panel(app: &mut App, size: egui::Vec2) {
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -4000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    let pointer = egui::Event::PointerMoved(egui::pos2(100.0, 150.0));
    let ctx = app.ctx.clone();
    // The scroll is smoothed over several frames.
    let frames = std::iter::once(vec![pointer, wheel]).chain((0..60).map(|_| Vec::new()));
    for events in frames {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
    }
}

/// The points of rtklib2 alone over `bytes`, with the weight as `weighted` says.
fn library(bytes: &[u8], weighted: bool) -> Points {
    let mut session = UbxSppSession::new(spp_options(weighted));
    let mut events = Vec::new();
    session.push_bytes(bytes, &mut events);
    let update = crate::live_spp::tests::update(1, events, Instant::now());
    solution_points(&update)
        .map(|p: TrackPoint| (p.time(), p.ecef().map(f64::to_bits), p.kind()))
        .collect()
}

// Expected values: the library alone, with each of the two lists of options.
#[test]
fn the_second_track_is_the_library_without_the_weight() {
    let (mut app, _file) = opened("again-public", LOG);
    let (first, second) = (library(LOG, true), library(LOG, false));
    assert!(first != second, "the two lists give other points");
    assert!(processed(&app) == first);
    assert!(unweighted(&app).is_empty());
    compute(&mut app);
    assert!(unweighted(&app) == second);
    assert!(processed(&app) == first);
}

// The second pass shows the same stretch of time as the first one. Its expected points:
// the library over the log from the first message with a time, as the new run of that
// stretch starts.
#[test]
fn the_second_computation_takes_the_stretch_of_the_first() {
    let mut reader = FrameReader::new();
    reader.push(LOG);
    let (mut frames, mut tail) = (Vec::new(), Vec::new());
    while let Some(frame) = reader.next_frame() {
        let decoded = Decoded::from_frame(&frame);
        if !tail.is_empty() || RecordingClock::tick(&frame, &decoded) != Tick::None {
            tail.extend(frame.to_bytes());
        }
        frames.push(frame);
    }
    let mut bytes: Vec<u8> = frames[..200].iter().flat_map(Frame::to_bytes).collect();
    bytes.extend_from_slice(LOG);
    let (mut app, _file) = opened("again-jump", &bytes);
    let recording = app.entry().recording().expect("a recording");
    let left_out = recording.facts().expect("read").left_out;
    assert!(left_out.is_some(), "the time jumps");
    compute(&mut app);
    assert!(processed(&app) == library(&tail, true));
    assert!(unweighted(&app) == library(&tail, false));
}

#[test]
fn the_second_computation_leaves_the_first_track_history_and_moment() {
    let (mut app, _file) = opened("again-keeps", &mixed_dated());
    app.view = View::Device;
    let timeline = app.entry().timeline().expect("epochs");
    let layer = timeline.layer();
    let at = layer.midnight + layer.times[30];
    app.cursor.keep(at);
    let end = Instant::now() + Duration::from_secs(60);
    while app.entry().replay().and_then(Replay::shown).is_none() {
        texts(&mut app, SCREEN);
        let ctx = app.ctx.clone();
        app.poll(&ctx);
        assert!(Instant::now() < end, "a moment is worked out");
        std::thread::sleep(Duration::from_millis(1));
    }
    let raw = TrackOrigin::Raw(id(&app));
    let before = (
        points(&app.entry().model, raw),
        processed(&app),
        history(&app.entry().model),
        app.entry().replay().and_then(Replay::shown),
        app.cursor.at(),
        format!("{:?}", app.entry().model.live.pvt),
    );
    compute(&mut app);
    assert!(!unweighted(&app).is_empty());
    let after = (
        points(&app.entry().model, raw),
        processed(&app),
        history(&app.entry().model),
        app.entry().replay().and_then(Replay::shown),
        app.cursor.at(),
        format!("{:?}", app.entry().model.live.pvt),
    );
    assert!(before == after);
}

#[test]
fn the_row_and_the_button_follow_the_second_track() {
    let (mut app, _file) = opened("again-row", &mixed_dated());
    app.view = View::Rtklib2;
    let before = all(&mut app);
    assert!(before.contains(AGAIN_TEXT) && !before.contains(UNWEIGHTED_WORD));
    assert!(!before.contains(UNWEIGHTED_TEXT));
    let at = place_of(&mut app, AGAIN_TEXT);
    click(&mut app, at);
    let waits = all(&mut app);
    assert!(matches!(again(&app), Again::Waiting));
    for part in [UNWEIGHTED_WORD, "Waiting", "Cancel"] {
        assert!(waits.contains(part), "{part}: {waits}");
    }
    assert!(!waits.contains(AGAIN_TEXT));
    let ctx = app.ctx.clone();
    app.poll(&ctx);
    assert!(matches!(again(&app), Again::Running(_)));
    assert!(all(&mut app).contains('%'));
    finish(&mut app);
    let done = all(&mut app);
    for part in [UNWEIGHTED_WORD, UNWEIGHTED_TEXT] {
        assert!(done.contains(part), "{part}: {done}");
    }
    assert!(!done.contains(AGAIN_TEXT) && !done.contains("Cancel"));
    // The plots name it, after the two tracks of the recording.
    let names: Vec<&str> = app.entry().plots().map(|(_, file)| file.name()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(names[2].ends_with(", no weight"), "{names:?}");
    // With the track of rtklib2 off, the strip keeps to it before the second one.
    let origins = [
        TrackOrigin::Processed(id(&app)),
        TrackOrigin::Unweighted(id(&app)),
    ];
    let (sources, _) = app.receivers.for_map();
    let shown = app.layers.shown_all(&sources, &app.files, true);
    let strip = strip_of(&[], &shown, &sources);
    assert!(
        matches!(strip, Some(StripSource::Track { name, .. }) if name.ends_with(", processed"))
    );
    assert!(
        origins
            .iter()
            .all(|&origin| shown.iter().any(|one| one.track.origin() == origin))
    );
}

#[test]
fn the_second_track_can_be_removed_and_computed_again() {
    let (mut app, _file) = opened("again-remove", &mixed_dated());
    compute(&mut app);
    let first = unweighted(&app);
    click_spoken(&mut app, SCREEN, "Menu of No weight");
    let at = place_of(&mut app, "Remove");
    click(&mut app, at);
    let text = all(&mut app);
    assert!(unweighted(&app).is_empty());
    assert_eq!(app.entry().plots().count(), 2);
    assert!(text.contains(AGAIN_TEXT), "{text}");
    assert!(!text.contains(UNWEIGHTED_WORD), "{text}");
    compute(&mut app);
    assert!(unweighted(&app) == first);
}

#[test]
fn a_second_computation_that_is_cancelled_or_closed_gives_no_track() {
    let (mut app, _file) = opened("again-cancel", &mixed_dated());
    let at = place_of(&mut app, AGAIN_TEXT);
    click(&mut app, at);
    let ctx = app.ctx.clone();
    app.poll(&ctx);
    assert!(matches!(again(&app), Again::Running(_)));
    let at = place_of(&mut app, "Cancel");
    click(&mut app, at);
    assert!(matches!(again(&app), Again::Idle));
    finish(&mut app);
    assert!(unweighted(&app).is_empty());
    assert!(all(&mut app).contains(AGAIN_TEXT));
    let at = place_of(&mut app, AGAIN_TEXT);
    click(&mut app, at);
    app.poll(&ctx);
    let at = place_of(&mut app, "Close");
    click(&mut app, at);
    assert_eq!(app.receivers.len(), 1);
    assert!(app.entry().recording().is_none());
    finish(&mut app);
}

#[test]
fn a_second_computation_waits_for_the_reading_of_another_recording() {
    let (mut app, _file) = opened("again-queue", &mixed_dated());
    let first = id(&app);
    let other = LogFile::new("again-queue-other", &mixed_dated());
    app.open_recording(other.path());
    app.receivers.compute_again(first);
    let ctx = app.ctx.clone();
    app.poll(&ctx);
    let read: Vec<bool> = app
        .receivers
        .iter()
        .filter_map(|one| one.recording().map(|r| r.is_reading()))
        .collect();
    assert_eq!(read, [false, true]);
    let of_first = app.receivers.get(first).and_then(Receiver::recording);
    assert!(matches!(of_first.expect("it").again, Again::Waiting));
    finish(&mut app);
    app.receivers.select(first);
    assert!(!unweighted(&app).is_empty());
}

#[test]
fn a_file_that_changed_gives_no_second_track() {
    let (mut app, file) = opened("again-changed", &mixed_dated());
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(file.path(), mixed_dated()).expect("written again");
    compute(&mut app);
    assert!(matches!(again(&app), Again::Failed(text) if text == CHANGED_TEXT));
    assert!(unweighted(&app).is_empty());
    let text = all(&mut app);
    assert!(
        text.contains(CHANGED_TEXT) && text.contains(AGAIN_TEXT),
        "{text}"
    );
}

#[test]
fn a_recording_without_positions_of_rtklib2_has_no_button() {
    let (mut app, _file) = opened("again-none", &stretch(100, 8));
    assert!(processed(&app).is_empty());
    let text = all(&mut app);
    assert!(
        text.contains("Make RINEX...") && !text.contains(AGAIN_TEXT),
        "{text}"
    );
}

// Eight entries in a small window: the list scrolls, and the buttons of the block stay
// whole.
#[test]
fn three_rows_of_eight_entries_fit_a_small_window() {
    let (mut app, _file) = opened("again-fit", &mixed_dated());
    compute(&mut app);
    let selected = id(&app);
    for _ in 1..RECEIVERS_MAX {
        app.receivers.add_selected();
    }
    app.receivers.select(selected);
    app.view = View::Device;
    let size = egui::vec2(800.0, 500.0);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let whole = |found: &[(String, egui::Rect)], word: &str| {
        let mut places = found.iter().filter(|(t, _)| t == word);
        places.any(|(_, r)| screen.contains_rect(*r))
    };
    let before = texts(&mut app, size);
    for row in ["Raw", "Processed", UNWEIGHTED_WORD] {
        assert!(whole(&before, row), "{row}");
    }
    assert!(
        !whole(&before, "Make RINEX..."),
        "the list is longer than the window"
    );
    scroll_left_panel(&mut app, size);
    let found = texts(&mut app, size);
    for word in ["Make RINEX...", "Close"] {
        let places: Vec<_> = found.iter().filter(|(t, _)| t == word).collect();
        assert_eq!(places.len(), 1, "{word}");
        assert!(screen.contains_rect(places[0].1), "{word}");
        let over = found
            .iter()
            .filter(|(t, r)| t != word && r.intersects(places[0].1));
        assert_eq!(over.count(), 0, "{word}");
    }
}
