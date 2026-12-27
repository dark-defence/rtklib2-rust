//! Draw tests of the view rtklib2 with RTK. Made-up data.

use rtklib2_core::Error;
use rtklib2_core::ephemeris::LiveNavigationError;
use rtklib2_core::spp::SolutionStatus;
use rtklib2_formats::ubx::nav::{CarrierSolution, FixType};
use rtklib2_stream::session::SessionEvent;

use super::*;
use crate::live_rtk::BaseFacts;
use crate::live_spp::EpochCounts;
use crate::live_spp::tests::{epoch_time, solution};

/// The facts of a made-up base.
fn facts() -> BaseFacts {
    BaseFacts {
        satellites: Some(128),
        position_known: true,
        age_s: Some(31.4),
        baseline_m: Some(12_340.0),
        bad_messages: 1_000_000,
        without_time: 1_000_000,
    }
}

/// A window on the view with a port, a run of RTK and both boxes of the switch.
fn rtk_app() -> App {
    let mut app = spp_app(true, true);
    assert!(
        app.entry_mut()
            .spp_switch
            .set_method(true, false)
            .is_empty()
    );
    app.entry_mut().model.spp.start(SppRun::test_rtk(1));
    app
}

/// An update of the RTK run with these events and the made-up facts.
fn rtk_update(events: Vec<SessionEvent>, at: Instant) -> Event {
    let mut update = update(1, events, at);
    update.run = SppRun::test_rtk(1);
    update.store = five_system_store();
    update.base = Some(facts());
    Event::Spp(update)
}

/// An epoch with a solution of this status.
fn rtk_solved(tow: f64, status: SolutionStatus) -> SessionEvent {
    let time = epoch_time(tow);
    let mut made = solution(time, ecef(1e-5, 0.0, 10.0));
    made.status = status;
    made.ratio = Some(1.8);
    SessionEvent::Epoch {
        time,
        result: Ok(made),
    }
}

#[test]
fn the_rtk_view_draws_a_fix_and_gives_the_track_its_types() {
    let mut app = rtk_app();
    let at = test_now();
    let mut fix = pvt(1000, 0.0);
    fix.fix_type = FixType::Fix3D;
    fix.carrier_solution = CarrierSolution::Fixed;
    let message = Decoded::NavPvt(Box::new(fix));
    app.entry_mut().model.apply(Event::Message(message, at));
    let events = vec![
        rtk_solved(0.0, SolutionStatus::Float),
        rtk_solved(1.0, SolutionStatus::Fix),
    ];
    app.entry_mut().model.apply(rtk_update(events, at));
    let drawn = draw_spp(&mut app);
    for part in [
        "Solution: fix",
        "a fix needs 3.0",
        "12.3 km away",
        ", RTK fix, dt 0.0 ms",
        "2 with a solution (1 fix), 0 without, 1 paired",
        "RTK kinematic, GPS",
    ] {
        assert!(drawn.has(part), "{part}: {}", drawn.text);
    }
    assert!(!drawn.has("other systems"), "{}", drawn.text);
    let kinds: Vec<SolutionKind> = app
        .entry()
        .model
        .tracks
        .tracks()
        .iter()
        .find(|track| matches!(track.origin(), TrackOrigin::Processed(_)))
        .expect("the track Processed")
        .points()
        .map(TrackPoint::kind)
        .collect();
    assert_eq!(kinds, [SolutionKind::Float, SolutionKind::Fix]);
}

// A click on a radio button changes the method only; the greyed box of the weight takes
// no click.
#[test]
fn a_click_on_a_radio_button_changes_the_method_only() {
    let mut app = spp_app(false, false);
    for (label, rtk) in [
        ("RTK", true),
        ("Weight by signal strength", true),
        ("Single point", false),
    ] {
        let boxes = |app: &App| {
            let switch = &app.entry().spp_switch;
            (switch.is_on(), switch.is_weighted())
        };
        let before = boxes(&app);
        place_of(&mut app, label);
        let at = place_of(&mut app, label);
        click(&mut app, at);
        assert_eq!(app.entry().spp_switch.is_rtk(), rtk, "{label}");
        assert_eq!(boxes(&app), before, "{label}");
        assert_eq!(app.entry().model.spp.run(), None, "{label}");
        assert!(app.entry_mut().model.take_outbox().is_empty(), "{label}");
    }
}

// A change of the method keeps the samples and draws the mark of the new one.
#[test]
fn a_change_of_the_method_draws_its_mark() {
    for (to_rtk, mark) in [(true, "\nRTK\n"), (false, "\nsingle point\n")] {
        let mut app = spp_app(true, true);
        let switch = &mut app.entry_mut().spp_switch;
        let _ = switch.set_method(!to_rtk, false);
        let run = if to_rtk {
            SppRun::test(1)
        } else {
            SppRun::test_rtk(1)
        };
        app.entry_mut().model.spp.start(run);
        let at = test_now();
        let difference = crate::compare::Difference {
            east: 1.0,
            north: 1.0,
            up: 1.0,
        };
        let history = &mut app.entry_mut().model.history;
        history.push_difference(at, difference);
        let steps = app.entry_mut().spp_switch.set_method(to_rtk, true);
        app.entry_mut().do_spp_steps_at(steps, at);
        let drawn = draw_spp(&mut app);
        assert_eq!(app.entry().model.history.differences(at).count(), 1);
        // The radio button says "RTK" too: a mark adds one more.
        let lines = drawn.text.matches(mark).count();
        assert_eq!(lines, if to_rtk { 2 } else { 1 }, "{}", drawn.text);
    }
}

// A change of the method starts the track and the counts again.
#[test]
fn a_change_of_the_method_starts_the_track_and_the_counts_again() {
    let mut app = rtk_app();
    let at = test_now();
    for rtk in [false, true] {
        let mut given = rtk_update(vec![rtk_solved(1.0, SolutionStatus::Float)], at);
        if let Event::Spp(update) = &mut given {
            update.run = app.entry().model.spp.run().expect("a run");
        }
        app.entry_mut().model.apply(given);
        assert_eq!(app.entry().model.spp.counts().with_solution, 1);
        assert_eq!(processed_points(&app), 1);
        let steps = app.entry_mut().spp_switch.set_method(rtk, true);
        app.entry_mut().do_spp_steps_at(steps, at);
        assert_eq!(app.entry().model.spp.counts(), EpochCounts::default());
        assert_eq!(processed_points(&app), 0);
    }
}

/// The number of points of the track Processed of the selected receiver.
fn processed_points(app: &App) -> usize {
    let tracks = app.entry().model.tracks.tracks().iter();
    tracks
        .filter(|track| matches!(track.origin(), TrackOrigin::Processed(_)))
        .map(|track| track.points().count())
        .sum()
}

/// The state texts that wait for the base.
const WAITS_FOR_BASE: &str = "Waiting for base data. They come from the caster";
const WAITS_FOR_POSITION: &str = "Waiting for the position of the base station";

/// An update with no facts of a base yet and one epoch without a solution.
fn waiting_update(error: Error, at: Instant) -> Event {
    let mut given = rtk_update(vec![failed(1.0, error)], at);
    if let Event::Spp(update) = &mut given {
        update.base = Some(BaseFacts::default());
    }
    given
}

// Each state of an RTK run is drawn with its words in both themes.
#[test]
fn the_rtk_view_draws_each_of_its_states() {
    let one = |event| vec![event];
    let age = Error::AgeOfDifferential { age: 31.4 };
    let error = LiveNavigationError::InvalidTime;
    let states = [
        (one(failed(1.0, Error::NoBaseObservations)), WAITS_FOR_BASE),
        (
            one(failed(1.0, Error::BasePositionUnknown)),
            WAITS_FOR_POSITION,
        ),
        (
            one(rtk_solved(1.0, SolutionStatus::Float)),
            "Solution: float",
        ),
        (one(rtk_solved(1.0, SolutionStatus::Fix)), "Solution: fix"),
        (
            one(rtk_solved(1.0, SolutionStatus::Dgps)),
            "Solution: corrected",
        ),
        (
            one(failed(1.0, Error::NoCommonSatellites)),
            "No solution: no common satellite",
        ),
        (
            one(failed(1.0, age)),
            "No solution: the base data are 31.4 s old, the limit is 30 s.",
        ),
        (
            one(SessionEvent::Stopped { error }),
            "Calculation stopped: invalid observation time.",
        ),
    ];
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for (events, words) in &states {
            let mut app = rtk_app();
            app.ctx.set_theme(theme);
            app.entry_mut()
                .model
                .apply(rtk_update(events.clone(), test_now()));
            let drawn = draw_spp(&mut app);
            assert!(drawn.has(words), "{words}: {}", drawn.text);
        }
    }
}

// Each wait for the base ends: the data come, the port is lost, or a new connection
// starts a new run.
#[test]
fn each_wait_for_the_base_ends() {
    // The notes of the row in the list are whole lines: the state texts hold their words.
    for (error, words, note) in [
        (
            Error::NoBaseObservations,
            WAITS_FOR_BASE,
            "\nfor base data\n",
        ),
        (
            Error::BasePositionUnknown,
            WAITS_FOR_POSITION,
            "\nfor the position of the base\n",
        ),
    ] {
        let at = test_now();
        let waiting = || {
            let mut app = rtk_app();
            app.entry_mut()
                .model
                .apply(waiting_update(error.clone(), at));
            let drawn = draw_spp(&mut app);
            assert!(drawn.has(words), "premise: {}", drawn.text);
            assert!(drawn.has(note), "premise: {}", drawn.text);
            app
        };

        let mut app = waiting();
        let data = rtk_update(vec![rtk_solved(2.0, SolutionStatus::Float)], at);
        app.entry_mut().model.apply(data);
        let drawn = draw_spp(&mut app);
        assert!(!drawn.has(words) && drawn.has("Solution: float"));
        assert!(!drawn.has(note), "{}", drawn.text);

        let mut app = waiting();
        let lost = Event::Disconnected("Disconnected: gone".to_owned());
        app.entry_mut().model.apply(lost);
        let drawn = draw_spp(&mut app);
        assert!(!drawn.has(words), "{}", drawn.text);
        assert!(!drawn.has(note), "{}", drawn.text);
        assert!(drawn.has("It starts when a port is open."));

        // The next connection of the port.
        app.entry_mut()
            .model
            .begin_connect("/dev/x", TagIssuer::default(), &[]);
        app.entry_mut().model.apply(Event::Opened);
        let steps = app.entry_mut().spp_switch.on_connect();
        app.entry_mut().do_spp_steps_at(steps, at);
        let drawn = draw_spp(&mut app);
        assert!(!drawn.has(words), "{}", drawn.text);
        assert!(!drawn.has(note), "{}", drawn.text);
        assert!(drawn.has("Waiting for RXM-RAWX"), "{}", drawn.text);
    }
}

// The longest state text, the boxes, the radio buttons and the rows lie inside a small
// window in both themes. A frame with a clash of two ids fails in `frame_of`.
#[test]
fn the_rtk_view_fits_a_small_window() {
    let size = egui::vec2(800.0, 500.0);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let mut app = rtk_app();
        app.ctx.set_theme(theme);
        let at = test_now();
        let mut fix = pvt(1000, 0.0);
        fix.diff_soln = true;
        fix.fix_type = FixType::Fix3D;
        let message = Decoded::NavPvt(Box::new(fix));
        app.entry_mut().model.apply(Event::Message(message, at));
        let age = Error::AgeOfDifferential { age: 31.4 };
        let events = vec![rtk_solved(1.0, SolutionStatus::Float), failed(2.0, age)];
        app.entry_mut().model.apply(rtk_update(events, at));
        let mut shapes = Vec::new();
        for _ in 0..FRAMES {
            let ctx = app.ctx.clone();
            frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui));
            shapes = clipped_of(&mut app, size, Vec::new());
        }
        let texts = placed_texts(&shapes);
        for part in [
            "rtklib2 position",
            "Single point",
            "Weight by signal strength",
            "base data at most 30 s old",
            "No solution: the base data are 31.4 s old",
        ] {
            assert_in_view(&texts, size, |text| text.contains(part), part);
        }
        for (text, rect, _) in &texts {
            assert!(rect.right() <= size.x, "{theme:?} {text}: {rect:?}");
        }

        // A newest epoch with a solution and a pair has the longest rows.
        let events = vec![rtk_solved(1.0, SolutionStatus::Float)];
        app.entry_mut().model.apply(rtk_update(events, at));
        for _ in 0..FRAMES {
            let ctx = app.ctx.clone();
            frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui));
            shapes = clipped_of(&mut app, size, Vec::new());
        }
        let texts = placed_texts(&shapes);
        for part in [
            "Solution: float",
            "Q 2 float",
            "a fix needs 3.0",
            "12.3 km away",
        ] {
            assert_in_view(&texts, size, |text| text.contains(part), part);
        }
        let receiver = ", with corrections, dt";
        assert!(texts.iter().any(|(text, ..)| text.contains(receiver)));
        for (text, rect, _) in &texts {
            assert!(rect.right() <= size.x, "{theme:?} {text}: {rect:?}");
        }
    }
}
