//! The dialogs of the view Configuration with several receivers: what is pressed, and
//! what changes while a dialog is open. No port is opened.

use super::*;
use crate::config_base::{ROVER, SURVEY};
use crate::config_model::card_tests::{Ram, ram};
use crate::config_model::tests::loaded_with;
use crate::config_model::{ConfigModel, Confirm};
use rtklib2_formats::ubx::cfg::Layer;

#[derive(Clone, Copy, Debug)]
enum Kind {
    ToBase,
    ToRover,
    Keep,
    Factory,
}

const KINDS: [Kind; 4] = [Kind::ToBase, Kind::ToRover, Kind::Keep, Kind::Factory];

/// A receiver with the dialog of `kind` not yet open: the memory kept for good holds
/// the settings, and the factory values differ from a base.
fn model(kind: Kind) -> ConfigModel {
    let now = match kind {
        Kind::ToBase => ram(0, 0, true),
        _ => ram(2, 2, true),
    };
    let factory = ram(0, 0, false);
    let values = |values: &Ram| values.iter().map(|(id, raw)| (*id, *raw)).collect();
    loaded_with(|layer| match layer {
        Layer::Ram => values(&now),
        Layer::Flash => values(&now),
        Layer::Default => values(&factory),
        _ => Vec::new(),
    })
    .0
}

fn open(config: &mut ConfigModel, kind: Kind) {
    let mut tags = TagIssuer::default();
    match kind {
        Kind::ToBase => {
            config.set_mode(SURVEY);
            config.press_write(&mut tags);
        }
        Kind::ToRover => {
            config.set_mode(ROVER);
            config.press_write(&mut tags);
        }
        // Nothing is lost while the memories equal RAM: forget the kept one.
        Kind::Keep => config.ask_keep(None),
        Kind::Factory => config.ask_defaults(),
    }
    assert!(config.confirm().is_some(), "{kind:?}");
}

/// Two connected receivers in the view Configuration, the first one selected with the
/// dialog of `kind` open. Returns the ends of both connections.
fn two_with_dialog(kind: Kind) -> (App, [Ends; 2]) {
    let mut app = with_receivers(2);
    app.view = View::Configuration;
    let [first, second] = [ids(&app)[0], ids(&app)[1]];
    let ends = [(second, "b"), (first, "a")].map(|(id, path)| {
        app.receivers.select(id);
        let ends = connect(&mut app, path);
        app.receivers.selected_mut().model.config = model(kind);
        ends
    });
    let [of_second, of_first] = ends;
    let config = &mut app.receivers.selected_mut().model.config;
    if matches!(kind, Kind::Keep) {
        forget_kept(config);
    }
    open(config, kind);
    map_frame(&mut app, Vec::new());
    map_frame(&mut app, Vec::new());
    (app, [of_first, of_second])
}

/// Makes the values of now differ from what a restart would give.
fn forget_kept(config: &mut ConfigModel) {
    let lost = loaded_with(|layer| {
        let now = ram(2, 2, true);
        let factory = ram(0, 0, false);
        let values = match layer {
            Layer::Ram => now,
            Layer::Default => factory,
            _ => Ram::new(),
        };
        values.into_iter().collect()
    });
    *config = lost.0;
}

fn sent(ends: &Ends) -> Vec<Command> {
    ends.0.try_iter().collect()
}

/// The place of a button of the open dialog.
fn button(app: &mut App, text: &str) -> egui::Pos2 {
    let texts = texts_of(app, SCREEN);
    let found = texts.iter().find(|(shown, _)| shown == text);
    found.unwrap_or_else(|| panic!("no {text}")).1.center()
}

fn ok_text(app: &App) -> String {
    let config = &app.receivers.selected().model.config;
    config.dialog().expect("a dialog").ok
}

#[test]
fn ok_of_each_dialog_sends_to_the_receiver_of_the_dialog_only() {
    for kind in KINDS {
        let (mut app, [first, second]) = two_with_dialog(kind);
        let ok = ok_text(&app);
        let at = button(&mut app, &ok);
        click(&mut app, at);
        assert!(!sent(&first).is_empty(), "{kind:?}");
        assert!(sent(&second).is_empty(), "{kind:?}");
    }
}

#[test]
fn cancel_and_a_click_outside_of_each_dialog_send_nothing() {
    for kind in KINDS {
        for outside in [false, true] {
            let (mut app, [first, second]) = two_with_dialog(kind);
            let changes = app.receivers.selected().model.config.changes();
            let at = if outside {
                egui::pos2(5.0, 5.0)
            } else {
                button(&mut app, "Cancel")
            };
            click(&mut app, at);
            map_frame(&mut app, Vec::new());
            let config = &app.receivers.selected().model.config;
            assert!(config.confirm().is_none(), "{kind:?} {outside}");
            assert_eq!(config.changes(), changes);
            assert!(sent(&first).is_empty() && sent(&second).is_empty());
        }
    }
}

#[test]
fn a_dialog_does_not_move_to_another_receiver() {
    for kind in KINDS {
        let (mut app, [first, second]) = two_with_dialog(kind);
        let ok = ok_text(&app);
        let at = button(&mut app, &ok);
        let other = ids(&app)[1];
        app.receivers.select(other);
        map_frame(&mut app, Vec::new());
        map_frame(&mut app, Vec::new());
        let config = &app.receivers.selected().model.config;
        assert_eq!(config.confirm(), None::<&Confirm>, "{kind:?}");
        assert!(!says(&mut app, &ok), "{kind:?}");
        click(&mut app, at);
        assert!(
            sent(&first).is_empty() && sent(&second).is_empty(),
            "{kind:?}"
        );
    }
}

#[test]
fn a_dialog_of_a_lost_connection_writes_nothing() {
    for kind in KINDS {
        let (mut app, [first, second]) = two_with_dialog(kind);
        let ok = ok_text(&app);
        let lost = Event::Disconnected("Disconnected: gone".to_owned());
        app.receivers.selected_mut().model.apply(lost);
        map_frame(&mut app, Vec::new());
        map_frame(&mut app, Vec::new());
        let status = &app.receivers.selected().model.status;
        assert_eq!(status, "Disconnected: gone", "{kind:?}");
        let at = button(&mut app, &ok);
        click(&mut app, at);
        assert!(
            sent(&first).is_empty() && sent(&second).is_empty(),
            "{kind:?}"
        );
    }
}
