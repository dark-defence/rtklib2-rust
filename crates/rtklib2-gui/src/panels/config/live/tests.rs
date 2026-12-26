//! Draw tests of the live data of the card. All values are made up; the points lie
//! on the equator.

use std::time::{Duration, Instant};

use eframe::egui;
use rtklib2_formats::ubx::Message;
use rtklib2_formats::ubx::nav::{FixType, HpPosition, NavHpPosLlh, NavPvt};
use rtklib2_formats::ubx::nav_svin::NavSvin;

use super::super::tests::{SMALL, Screen, TALL};
use super::*;
use crate::config_model::card_tests::{ram, read};
use crate::config_model::{NO_END_TEXT, NO_TIME_TEXT};
use crate::live_spp::tests::pvt;
use crate::message::Latest;

/// Live data with a fix on the equator, arrived at `at`: horizontal accuracy 0.3 m
/// and vertical accuracy 0.4 m, so 0.5 m in 3D.
fn live(fix_ok: bool, at: Instant) -> LiveData {
    let mut hp = NavHpPosLlh::from_payload(&[0; 36]).expect("36 zero bytes decode");
    hp.position = Some(HpPosition {
        lon_deg: 0.0,
        lat_deg: 0.0,
        height_m: 10.0,
        hmsl_m: 10.0,
    });
    (hp.h_acc_m, hp.v_acc_m) = (0.3, 0.4);
    LiveData {
        pvt: Some(Latest {
            value: NavPvt {
                fix_type: FixType::Fix3D,
                ..pvt(1000, fix_ok, Some(0.0))
            },
            at,
        }),
        hp_pos: Some(Latest { value: hp, at }),
        ..LiveData::default()
    }
}

/// A screen whose frames are drawn `age` after the live data arrived.
fn screen(data: LiveData, at: Instant, age: Duration) -> Screen {
    let mut screen = Screen::new(TALL);
    screen.live = Some((data, at + age));
    screen
}

fn button_is_off(screen: &Screen, model: &mut ConfigModel) -> bool {
    let drawn = screen.settle(model);
    drawn.node(TAKE_NAME).expect("the button").is_disabled()
}

#[test]
fn the_button_stands_in_the_survey_card_and_the_known_point_card_only() {
    let at = Instant::now();
    for (mode, there) in [(0, false), (1, true), (2, true)] {
        let screen = screen(live(true, at), at, Duration::ZERO);
        let drawn = screen.settle(&mut read(&ram(mode, 0, true)).0);
        assert_eq!(drawn.has(TAKE_NAME), there, "mode {mode}");
    }
}

#[test]
fn the_button_is_off_without_a_live_position() {
    let at = Instant::now();
    let old = Duration::from_secs(4);
    let none = LiveData::default();
    let lost = {
        let mut data = live(true, at);
        data.hp_pos.as_mut().expect("there").value.position = None;
        data
    };
    for (data, age, mode, reason) in [
        (none, Duration::ZERO, 1, NO_LIVE_TEXT),
        (live(true, at), old, 1, NO_LIVE_TEXT),
        (live(false, at), Duration::ZERO, 1, NO_FIX_TEXT),
        (lost, Duration::ZERO, 1, NO_FIX_TEXT),
        (live(true, at), Duration::ZERO, 2, KNOWN_TEXT),
    ] {
        let screen = screen(data, at, age);
        let mut model = read(&ram(mode, 0, true)).0;
        assert!(button_is_off(&screen, &mut model), "{reason}");
        assert!(screen.settle(&mut model).has(reason), "{reason}");
    }
    let mut screen = screen(live(true, at), at, Duration::from_secs(3));
    let mut model = read(&ram(1, 0, true)).0;
    assert!(!button_is_off(&screen, &mut model), "3 s is still live");
    screen.connected = false;
    assert!(button_is_off(&screen, &mut model));
}

#[test]
fn a_press_of_the_button_only_fills_the_fields() {
    let at = Instant::now();
    let screen = screen(live(true, at), at, Duration::ZERO);
    let mut model = read(&ram(1, 2, false)).0;
    let button = screen.press(&mut model, TAKE_NAME);
    assert!(button.is_none(), "the press asks for no request");
    let drawn = screen.settle(&mut model);
    assert_eq!(model.mode(), Some(KNOWN));
    assert!(drawn.has("0.5000"), "the accuracy");
    assert!(drawn.has("10.0000"), "the height");
    assert!(drawn.has("not written"), "the bar shows a change");
    assert!(!drawn.has(FAR_TEXT));
    assert!(!model.busy());
}

#[test]
fn a_typed_point_far_from_the_receiver_is_warned_about() {
    let at = Instant::now();
    let screen = screen(live(true, at), at, Duration::ZERO);
    let mut model = read(&ram(0, 0, false)).0;
    model.set_mode(KNOWN);
    let [lat, lon, height] = crate::config_base::Form::Llh.keys();
    for (id, text) in [(lat, "0"), (lon, "0.001"), (height, "10")] {
        model.set_field(id, text);
    }
    assert!(screen.settle(&mut model).has(FAR_TEXT));
    model.set_field(lon, "0.0001");
    assert!(!screen.settle(&mut model).has(FAR_TEXT));
}

/// A survey state.
fn svin(duration_s: u32, accuracy_m: f64, valid: bool, active: bool) -> NavSvin {
    let mut svin = NavSvin::from_payload(&[0; 40]).expect("40 zero bytes decode");
    svin.duration_s = duration_s;
    svin.mean_accuracy_m = accuracy_m;
    svin.observations = duration_s;
    (svin.valid, svin.active) = (valid, active);
    svin
}

/// The lines of the card for a survey with 5 min and 5 m as limits.
fn lines(state: Option<NavSvin>) -> Vec<String> {
    let at = Instant::now();
    let mut values = ram(1, 2, false);
    for (key, number) in [
        (keys::TMODE_SVIN_MIN_DUR, 300),
        (keys::TMODE_SVIN_ACC_LIMIT, 50_000),
    ] {
        let raw = crate::config_base::raw(&key, number).expect("fits");
        values.insert(key.id, raw);
    }
    let data = LiveData {
        svin: state.map(|value| Latest { value, at }),
        ..LiveData::default()
    };
    let seen = Seen {
        live: &data,
        now: at,
    };
    survey_lines(&read(&values).0, &seen)
}

#[test]
fn the_progress_says_why_the_survey_goes_on() {
    assert_eq!(
        lines(Some(svin(130, 6.24, false, true))),
        [
            "Survey: 2 min 10 s, 6.2 m reached.",
            "It goes on until both are met: at least 5 min, and 5 m or better.",
        ]
    );
    // The accuracy is met, the time is not: it goes on.
    assert_eq!(
        lines(Some(svin(299, 0.5, false, true)))[1],
        "It goes on until both are met: at least 5 min, and 5 m or better."
    );
    assert_eq!(
        lines(Some(svin(300, 6.2, false, true)))[1],
        "The shortest time is over. It goes on until the accuracy is 5 m or better."
    );
    assert_eq!(
        lines(Some(svin(300, 5.0, false, true))),
        ["Survey: 5 min, 5.0 m reached."]
    );
}

#[test]
fn the_progress_says_when_the_survey_is_done_or_not_running() {
    assert_eq!(
        lines(Some(svin(303, 0.834, true, false))),
        [
            "Survey done: 5 min 3 s, 0.83 m reached.",
            "\"Take the position of now\" and Write keep this point as a known point.",
        ]
    );
    assert_eq!(
        lines(Some(svin(0, 0.0, false, false))),
        ["No survey is running."]
    );
    assert_eq!(
        lines(Some(svin(0, 0.0, false, true))),
        ["Survey: 0 s, no position so far."]
    );
    assert_eq!(lines(None), ["Survey: waiting for the receiver."]);
    assert_eq!(time_text(3723), "1 h 2 min 3 s");
    assert_eq!(accuracy_text(12_345.66), "12,345.7 m");
}

#[test]
fn a_survey_that_is_not_written_is_not_called_running() {
    let at = Instant::now();
    let mut data = live(true, at);
    data.svin = Some(Latest {
        value: svin(9, 9.0, false, true),
        at,
    });
    let screen = screen(data, at, Duration::ZERO);
    let mut model = read(&ram(0, 0, false)).0;
    let drawn = screen.click(&mut model, "Base");
    assert!(drawn.has("The survey starts after Write."));
    assert!(!drawn.has("reached."));
}

#[test]
fn a_base_says_when_the_usb_port_sends_no_corrections() {
    let words = "The USB port sends no corrections: \"Send corrections (RTCM 3)\" is off.";
    let port = keys::USBOUTPROT_RTCM3X;
    let messages = crate::config_base::CORRECTIONS;
    let receiver = |port_on: bool, on: usize| {
        let mut values = ram(2, 2, true);
        let raw =
            |key, number: bool| crate::config_base::raw(key, i64::from(number)).expect("fits");
        values.insert(port.id, raw(&port, port_on));
        for (index, key) in messages.iter().enumerate() {
            values.insert(key.id, raw(key, index < on));
        }
        values
    };
    let screen = Screen::new(TALL);
    for (port_on, on, said) in [
        (false, 6, true),
        (false, 1, true),
        (false, 0, false),
        (true, 6, false),
    ] {
        let drawn = screen.settle(&mut read(&receiver(port_on, on)).0);
        assert_eq!(drawn.has(words), said, "{port_on} {on}");
    }
    let mut missing = receiver(false, 6);
    missing.remove(&port.id);
    assert!(!screen.settle(&mut read(&missing).0).has(words));
    let mut model = read(&receiver(false, 6)).0;
    let drawn = screen.settle(&mut model);
    let spoken = "Switch on Send corrections (RTCM 3)";
    assert!(drawn.node(spoken).is_some());
    let drawn = screen.click(&mut model, "Switch on");
    assert!(!drawn.has(words));
    assert_eq!(model.changes().len(), 1);
    assert_eq!(model.changes()[0].0, port.id);
    assert!(
        model.confirm().is_none() && !model.busy(),
        "nothing went out"
    );
}

#[test]
fn the_survey_card_with_its_longest_words_fits_800_by_500() {
    let at = Instant::now();
    // With a fix the words about the best source stand beside the button.
    for (dark, scale, fix_ok) in [(true, 1.0, false), (false, 2.0, false), (true, 2.0, true)] {
        let mut data = live(fix_ok, at);
        data.svin = Some(Latest {
            value: svin(130, 6.2, false, true),
            at,
        });
        let mut screen = screen(data, at, Duration::ZERO);
        screen.resize(SMALL, scale);
        screen.ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        let drawn = screen.settle(&mut read(&ram(1, 2, false)).0);
        for (text, rect, clip) in &drawn.texts {
            assert!(rect.left() >= clip.left() - 0.5, "{text}");
            assert!(rect.right() <= SMALL.x + 0.5, "{text}");
        }
    }
}

// Only a fix from satellites with a height gives the position of now.
#[test]
fn only_a_3d_fix_gives_the_position_of_now() {
    let at = Instant::now();
    for (fix_type, taken) in [
        (FixType::NoFix, false),
        (FixType::DeadReckoning, false),
        (FixType::Fix2D, false),
        (FixType::Fix3D, true),
        (FixType::GnssDeadReckoning, true),
        (FixType::TimeOnly, true),
        (FixType::Other(6), false),
    ] {
        let mut data = live(true, at);
        data.pvt.as_mut().expect("there").value.fix_type = fix_type;
        let screen = screen(data, at, Duration::ZERO);
        let mut model = read(&ram(1, 0, true)).0;
        assert_eq!(button_is_off(&screen, &mut model), !taken, "{fix_type:?}");
        let said = screen.settle(&mut model).has(NO_FIX_TEXT);
        assert_eq!(said, !taken, "{fix_type:?}");
    }
}

#[test]
fn the_button_names_the_best_source_until_a_survey_is_done() {
    let at = Instant::now();
    let said = |state: Option<NavSvin>, mode, fix_ok| {
        let mut data = live(fix_ok, at);
        data.svin = state.map(|value| Latest { value, at });
        let screen = screen(data, at, Duration::ZERO);
        screen
            .settle(&mut read(&ram(mode, 0, true)).0)
            .has(SOURCE_TEXT)
    };
    assert!(said(None, 1, true));
    assert!(said(Some(svin(60, 6.0, false, true)), 1, true));
    assert!(!said(Some(svin(303, 0.8, true, false)), 1, true));
    assert!(!said(None, 1, false), "the reason stands there");
    assert!(!said(None, 2, true), "a base with a known point");
}

/// A receiver that surveys with these limits, in s and in steps of 0.1 mm.
fn surveying(time: i64, limit: i64) -> crate::config_model::card_tests::Ram {
    let mut values = ram(1, 2, false);
    for (key, number) in [
        (keys::TMODE_SVIN_MIN_DUR, time),
        (keys::TMODE_SVIN_ACC_LIMIT, limit),
    ] {
        let raw = crate::config_base::raw(&key, number).expect("fits");
        values.insert(key.id, raw);
    }
    values
}

// A zero that the receiver holds is said, and stops no write of another setting.
#[test]
fn a_limit_of_zero_that_the_receiver_holds_is_said_and_blocks_nothing() {
    let at = Instant::now();
    for (time, limit, words) in [
        (300, 0, NO_END_TEXT),
        (0, 0, NO_END_TEXT),
        (0, 50_000, NO_TIME_TEXT),
    ] {
        let mut data = live(true, at);
        data.svin = Some(Latest {
            value: svin(60, 6.0, false, true),
            at,
        });
        let screen = screen(data, at, Duration::ZERO);
        let mut model = read(&surveying(time, limit)).0;
        model.set_number(keys::RATE_MEAS.id, 0.2).expect("a rate");
        let drawn = screen.settle(&mut model);
        assert!(drawn.has(words), "{time} {limit}");
        assert!(!drawn.has("0 m or better"), "{time} {limit}");
        assert!(!drawn.has(crate::config_base::ZERO_TEXT));
        let bar = model.bar();
        assert!(bar.edits && !bar.wrong, "{time} {limit}");
    }
}

// A zero that the user types is the error of its field, as before.
#[test]
fn a_typed_limit_of_zero_is_an_error_of_the_field() {
    let at = Instant::now();
    for (key, words) in [
        (keys::TMODE_SVIN_ACC_LIMIT, NO_END_TEXT),
        (keys::TMODE_SVIN_MIN_DUR, NO_TIME_TEXT),
    ] {
        let screen = screen(live(true, at), at, Duration::ZERO);
        let mut model = read(&surveying(300, 50_000)).0;
        model.set_field(key.id, "0");
        let drawn = screen.settle(&mut model);
        assert!(drawn.has(crate::config_base::ZERO_TEXT), "{}", key.name);
        assert!(!drawn.has(words), "{}", key.name);
        assert!(model.bar().wrong, "{}", key.name);
    }
}

// The mode is edited: the zero is an error, not only words.
#[test]
fn a_zero_limit_under_a_changed_mode_is_an_error() {
    let mut values = surveying(300, 0);
    let known = crate::config_base::raw(&keys::TMODE_MODE, 2).expect("fits");
    values.insert(keys::TMODE_MODE.id, known);
    let mut model = read(&values).0;
    model.set_mode(crate::config_base::SURVEY);
    // Without its typed start value the limit is the zero that the receiver holds.
    let limit = keys::TMODE_SVIN_ACC_LIMIT.id;
    model.undo(limit);
    assert_eq!(
        model.field_error(limit).as_deref(),
        Some("Must be more than 0.")
    );
    assert_eq!(model.survey_warning(), None);
    assert!(model.bar().wrong);
}
