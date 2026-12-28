//! Tests of the second computation of a recording, without the weight by signal
//! strength. All data is made up or the public log.

use std::time::Instant;

use eframe::egui;
use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};
use rtklib2_formats::ubx::{Frame, FrameReader};
use rtklib2_stream::session::UbxSppSession;

use super::compare_tests::{left_texts, numbered, thin_lines};
use super::draw_tests::{SCREEN, click, click_spoken, place_of, rings};
use super::recording_tests::{all, opened, texts};
use super::time_tests::{shown, texts_on_map};
use super::*;
use crate::estimate::Estimate;
use crate::intake::tests::LOG;
use crate::layers::UNWEIGHTED_WORD;
use crate::live_spp::spp_options;
use crate::map::ground::Base;
use crate::map::projection::Camera;
use crate::message::Decoded;
use crate::panels::config::tests::contrast;
use crate::panels::map::Distance;
use crate::panels::map::{Chosen, Lines, Referred};
use crate::panels::receivers::AGAIN_TEXT;
use crate::panels::rtklib2::UNWEIGHTED_TEXT;
use crate::receivers::RECEIVERS_MAX;
use crate::recording::tests::{LogFile, Points, history, mixed_dated, point_of, points, stretch};
use crate::recording::{Again, CHANGED_TEXT};
use crate::recording_clock::{RecordingClock, Tick};
use crate::track::{TrackPoint, solution_points};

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

/// Turns the wheel at `at` in a window of `size`, down to the end of what is there.
fn scroll_down(app: &mut App, size: egui::Vec2, at: egui::Pos2) {
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -4000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    let pointer = egui::Event::PointerMoved(at);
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
        .map(|point: TrackPoint| point_of(&point))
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
    scroll_down(&mut app, size, egui::pos2(100.0, 150.0));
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

/// A camera of `width_m` over the newest point of the track without the weight.
fn look_at_the_second_track(app: &mut App, width_m: f64) {
    let entry = id(app);
    let tracks = app.entry().model.tracks.tracks().iter();
    let mut found = tracks.filter(|track| track.origin() == TrackOrigin::Unweighted(entry));
    let track = found.next().expect("the track");
    let newest = track.points().next_back().expect("a point").ecef();
    let place = ecef_to_geodetic(&EcefPosition::from_raw(newest));
    app.view = View::Map;
    app.ground.base = Base::World;
    app.map.camera = Some(Camera {
        lat: place.latitude_rad(),
        lon: place.longitude_rad(),
        width_m,
    });
    app.map.stay();
}

/// The names of the recording on the map, each with its box.
fn map_names(app: &mut App, size: egui::Vec2) -> Vec<(String, egui::Rect)> {
    let (_, shapes) = shown(app, size);
    let mut found = texts_on_map(&shapes);
    // Below the head of the map and above the time bar.
    found.retain(|(text, rect)| {
        let inside = rect.top() > 100.0 && rect.bottom() < size.y - 80.0;
        text.starts_with("log.ubx") && inside
    });
    found
}

#[test]
fn the_track_without_the_weight_has_its_name_with_both_other_boxes_off() {
    let (mut app, _file) = opened("again-alone", &mixed_dated());
    compute(&mut app);
    let entry = id(&app);
    app.layers.hide(TrackOrigin::Raw(entry));
    app.layers.hide(TrackOrigin::Processed(entry));
    look_at_the_second_track(&mut app, 6.0);
    let names = map_names(&mut app, SCREEN);
    let names: Vec<&str> = names.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(names, ["log.ubx, no weight"]);
}

#[test]
fn the_names_of_three_tracks_do_not_cover_each_other() {
    let (mut app, _file) = opened("again-names", &mixed_dated());
    compute(&mut app);
    for width_m in [4.0, 40.0, 400.0] {
        look_at_the_second_track(&mut app, width_m);
        let names = map_names(&mut app, SCREEN);
        assert!(!names.is_empty(), "{width_m}");
        for (i, (text, rect)) in names.iter().enumerate() {
            for (other, after) in &names[i + 1..] {
                assert!(!rect.intersects(*after), "{width_m}: {text} and {other}");
            }
        }
    }
    // Near the two tracks of rtklib2 one name covers both marks.
    look_at_the_second_track(&mut app, 200.0);
    let names = map_names(&mut app, SCREEN);
    let mut names: Vec<&str> = names.iter().map(|(text, _)| text.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["log.ubx, processed", "log.ubx, raw"]);
}

#[test]
fn compare_takes_the_track_without_the_weight() {
    let (mut app, _file) = opened("again-compare", &mixed_dated());
    compute(&mut app);
    let entry = id(&app);
    app.map.compare.on = true;
    look_at_the_second_track(&mut app, 40.0);
    for reference in [
        TrackOrigin::Processed(entry),
        TrackOrigin::Unweighted(entry),
    ] {
        app.map.compare.reference = Some(Chosen::Track(reference));
        let words = all(&mut app);
        assert!(words.contains("log.ubx, no weight"), "{words}");
        let table = app.map.card.as_ref().and_then(|card| card.1.clone());
        let table = table.expect("a table");
        assert_eq!(table.rows.len(), 3, "{reference:?}");
        let (sources, _) = app.receivers.for_map();
        let shown = app.layers.shown_all(&sources, &app.files, true);
        let Referred::Track(at) = table.reference else {
            panic!("{:?}", table.reference);
        };
        assert_eq!(shown[at].track.origin(), reference);
        for row in &table.rows {
            let measured = matches!(row.distance, Distance::Of { .. });
            assert_eq!(measured, row.index != at, "{row:?}");
            // A line leads from the reference to each other track.
            assert_eq!(row.ends.is_some(), measured, "{row:?}");
            // Each has an estimate to draw an ellipse of.
            if shown[row.index].track.origin() != TrackOrigin::Raw(entry) {
                assert!(row.estimate != Estimate::None, "{row:?}");
            }
        }
    }
}

// Three tracks with long names: the head of the table of the view Plots lies over the
// rows, and each name keeps its tail.
#[test]
fn the_head_of_the_table_keeps_the_tails_and_stays_over_the_rows() {
    let (mut app, _file) = opened("again-head", &mixed_dated());
    compute(&mut app);
    let entry = id(&app);
    app.receivers.rename(entry, "station_on_the_roof_2024");
    app.view = View::Plots;
    // In the narrow window the table stands below the plots.
    for width in [800.0, 1280.0] {
        let size = egui::vec2(width, 900.0);
        // The scatter plot comes with the end of a computation and moves the table.
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            texts(&mut app, size);
            if !app.plots.computing() {
                break;
            }
            assert!(Instant::now() < end, "a computation runs");
            std::thread::sleep(Duration::from_millis(1));
        }
        // The pointer is over the strips: over a plot the wheel zooms the time.
        scroll_down(&mut app, size, egui::pos2(width - 200.0, 127.0));
        let found = texts(&mut app, size);
        // A head breaks at a blank, also inside "no weight".
        let of = |wanted: &str| {
            let mut texts = found.iter();
            texts.find(|(text, _)| text.replace('\n', " ") == wanted)
        };
        let epochs = of("Epochs").expect("the first row").1;
        for tail in ["raw", "processed", "no weight"] {
            let (_, rect) = of(tail).unwrap_or_else(|| panic!("{width}: {tail}"));
            assert!(rect.bottom() <= epochs.top(), "{width}: {tail}");
        }
        // The first lines of the three heads end with the comma before the tail.
        let firsts: Vec<_> = found
            .iter()
            .filter(|(text, _)| text.starts_with("st") && text.ends_with(','))
            .collect();
        assert_eq!(firsts.len(), 3, "{width}");
        for (text, rect) in firsts {
            assert!(rect.bottom() <= epochs.top(), "{width}: {text}");
        }
    }
}

// Far off, the tracks of a recording are too small to see: a ring with its name stands at
// their place, and a live receiver at the same place shares it.
#[test]
fn a_recording_seen_from_far_shares_a_ring_with_a_live_receiver_there() {
    let (mut app, _file) = opened("again-ring", &mixed_dated());
    compute(&mut app);
    let entry = id(&app);
    let live = ReceiverId::FIRST;
    let newest = {
        let tracks = app.entry().model.tracks.tracks().iter();
        let mut raw = tracks.filter(|track| track.origin() == TrackOrigin::Raw(entry));
        let track = raw.next().expect("the raw track");
        *track.points().next_back().expect("a point")
    };
    app.receivers.select(live);
    let store = &mut app.entry_mut().model.tracks;
    store.push(TrackOrigin::Raw(live), newest, Instant::now());
    app.receivers.select(entry);
    let width_m = 10_000.0;
    for second_only in [false, true] {
        look_at_the_second_track(&mut app, width_m);
        if second_only {
            app.layers.hide(TrackOrigin::Raw(entry));
            app.layers.hide(TrackOrigin::Processed(entry));
        }
        assert_eq!(rings(&mut app), 1, "{second_only}");
        let (_, shapes) = shown(&mut app, SCREEN);
        let names = texts_on_map(&shapes);
        let ring = names.iter().find(|(text, _)| text.contains("log.ubx"));
        let (text, _) = ring.expect("the name of the recording");
        assert!(text.contains("Receiver 1, not connected"), "{text}");
    }
}

// The names of the strips of the view Plots can be read in both themes.
#[test]
fn the_names_of_the_strips_have_a_contrast_of_4_5() {
    let (mut app, _file) = opened("again-strips", &mixed_dated());
    compute(&mut app);
    app.view = View::Plots;
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        app.ctx.set_theme(theme);
        let (_, shapes) = shown(&mut app, SCREEN);
        let back = app.ctx.style_of(theme).visuals.panel_fill;
        // Only a strip cuts these names; the head of the table breaks them.
        let names: Vec<_> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) => {
                    let words = text.galley.text();
                    let strip = words.contains("...") && words.contains(", ");
                    strip.then(|| (words, text.galley.job.sections[0].format.color))
                }
                _ => None,
            })
            .collect();
        assert!(!names.is_empty(), "{theme:?}");
        for (name, color) in names {
            let ratio = contrast(color, back);
            assert!(ratio >= 4.5, "{theme:?} {name}: {ratio}");
        }
    }
}

// A moment that is picked while the second computation runs stays, and the new track
// gets its mark at it.
#[test]
fn a_moment_picked_during_the_second_computation_holds_and_takes_its_track() {
    let (mut app, _file) = opened("again-moment", &mixed_dated());
    let entry = id(&app);
    let second = library(&mixed_dated(), false);
    let at = second[second.len() / 2].0.expect("a time");
    app.view = View::Map;
    app.map.compare.on = true;
    app.receivers.compute_again(entry);
    let ctx = app.ctx.clone();
    app.poll(&ctx);
    assert!(matches!(again(&app), Again::Running(_)));
    app.cursor.keep(at);
    texts(&mut app, SCREEN);
    let picked = app.cursor.at();
    assert!(picked.is_some());
    finish(&mut app);
    assert_eq!(app.cursor.at(), picked);
    let words = all(&mut app);
    assert!(words.contains("Metres at this moment"), "{words}");
    let table = app.map.card.as_ref().and_then(|card| card.1.clone());
    let table = table.expect("a table");
    let (sources, _) = app.receivers.for_map();
    let shown = app.layers.shown_all(&sources, &app.files, true);
    let mut rows = table.rows.iter();
    let row = rows.find(|row| shown[row.index].track.origin() == TrackOrigin::Unweighted(entry));
    let row = row.expect("the row");
    // A mark of this moment: it has a type, and it is not held from before.
    assert!(row.kind.is_some() && row.age_s.is_none(), "{row:?}");
}

/// The thin lines of the comparison and the texts of the left panel, once its numbers
/// are there, with the lines `lines`.
fn thin_lines_and_list(app: &mut App, lines: Lines) -> (usize, Vec<String>) {
    app.map.compare.lines = lines;
    let shapes = numbered(app, egui::vec2(SCREEN.x, 1_400.0));
    let texts = left_texts(&shapes).into_iter().map(|one| one.0).collect();
    (thin_lines(&shapes), texts)
}

/// The thin lines that the lines every N seconds add to those of the moment.
fn every_lines(app: &mut App) -> (usize, Vec<String>) {
    let (moment, _) = thin_lines_and_list(app, Lines::Moment);
    let (every, texts) = thin_lines_and_list(app, Lines::Every);
    (every - moment, texts)
}

#[test]
fn a_recording_with_three_tracks_has_three_rows_and_lines_to_two() {
    let (mut app, _file) = opened("again-numbers", &mixed_dated());
    compute(&mut app);
    let entry = id(&app);
    app.map.compare.on = true;
    app.map.compare.ellipses = false;
    app.map.compare.reference = Some(Chosen::Track(TrackOrigin::Processed(entry)));
    look_at_the_second_track(&mut app, 200.0);
    let (both, texts) = every_lines(&mut app);
    let numbers = texts.iter().filter(|text| text.ends_with(" m")).count();
    let references = texts.iter().filter(|text| *text == "reference").count();
    assert_eq!((numbers, references), (2, 1), "{texts:?}");
    app.layers.hide(TrackOrigin::Unweighted(entry));
    // Lines to Raw are left, and there were lines to the hidden track too.
    let (one, _) = every_lines(&mut app);
    assert!(one > 0 && both > one, "{one} {both}");
}

// Both computations of a recording with no moment of the reference, a file of another
// time: the value in the list is so short that the two names stay whole.
#[test]
fn names_stay_whole_beside_the_value_of_no_common_moment() {
    let (mut app, _file) = opened("again-list-values", LOG);
    compute(&mut app);
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/reference");
    app.open(vec![format!("{folder}/rtk_multi_ar_cont.pos").into()]);
    crate::open::tests::settle(&mut app.files, &app.ctx);
    app.view = View::Map;
    app.map.compare.on = true;
    // As narrow as the smallest window, and high enough that no row is out of view.
    let shapes = numbered(&mut app, egui::vec2(800.0, 1_400.0));
    let texts = left_texts(&shapes);
    let galleys = shapes.iter().filter_map(|shape| match shape {
        egui::Shape::Text(text) if !text.galley.elided => Some(text.galley.text()),
        _ => None,
    });
    let whole: Vec<&str> = galleys.collect();
    for name in ["Processed", UNWEIGHTED_WORD] {
        assert!(whole.contains(&name), "{name}: {texts:?}");
    }
    let said = texts.iter().filter(|one| one.0 == "no pair").count();
    assert_eq!(said, 2, "{texts:?}");
}
