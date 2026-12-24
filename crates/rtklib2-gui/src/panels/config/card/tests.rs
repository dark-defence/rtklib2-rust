//! Draw tests of the card of the receiver type.

use eframe::egui;
use rtklib2_formats::ubx::cfg::keys;

use super::super::tests::{SCREEN, SMALL, Screen, TALL};
use crate::config_base::{KNOWN, ROVER, SURVEY};
use crate::config_model::ConfigModel;
use crate::config_model::card_tests::{ram, read};
use crate::config_model::tests::loaded_with;

fn model(mode: i64, stored: bool) -> ConfigModel {
    read(&ram(mode, 2, stored)).0
}

#[test]
fn the_card_of_a_base_shows_its_point_and_its_corrections() {
    let screen = Screen::new(TALL);
    let drawn = screen.settle(&mut model(2, true));
    for text in [
        "Where is the base?",
        "Known point",
        "Coordinates as",
        "Latitude, longitude, height",
        "-10.123456789",
        "-20.000000005",
        "20.1234",
        "0.0200",
        "Send corrections on USB",
    ] {
        assert!(drawn.has(text), "{text}");
    }
    for name in ["Latitude", "Longitude", "Height", "Accuracy of the point"] {
        assert!(drawn.node(name).is_some(), "{name}");
    }
    assert!(!drawn.has("Take the position of now"));
}

#[test]
fn the_switch_shows_the_survey_and_what_changes_with_it() {
    let screen = Screen::new(TALL);
    let mut model = read(&ram(0, 0, false)).0;
    let drawn = screen.click(&mut model, "Base");
    assert_eq!(model.mode(), Some(SURVEY));
    for text in [
        "Not written yet.",
        "The receiver still works as a rover.",
        "With it changes: Kind of movement to \"Not moving\", was \"General use\".",
        "Shortest time",
        "= 1 min",
        "Accuracy to reach",
        "After each start the receiver measures again",
        "Changed, was Off",
        "Changed, was not set",
    ] {
        assert!(drawn.has(text), "{text}");
    }
    screen.click(&mut model, "Known point");
    let drawn = screen.settle(&mut model);
    assert_eq!(model.mode(), Some(KNOWN));
    assert!(drawn.has("Enter a number."));
    assert!(drawn.has("Coordinates as"));
    assert!(!drawn.has("Shortest time"));
    let drawn = screen.click(&mut model, "Rover");
    assert_eq!(model.mode(), Some(ROVER));
    assert!(!drawn.has("Where is the base?"));
}

#[test]
fn a_receiver_without_time_mode_shows_no_switch() {
    let screen = Screen::new(TALL);
    let mut values = ram(0, 0, false);
    values.retain(|id, _| {
        let name = keys::info(*id).map_or("", |key| key.name);
        !name.starts_with("CFG-TMODE-")
    });
    let drawn = screen.settle(&mut read(&values).0);
    assert!(drawn.has("This receiver cannot work as a base."));
    assert!(drawn.rect_of("Base").is_none());
}

#[test]
fn the_rover_card_shows_no_coordinates() {
    let screen = Screen::new(TALL);
    let mut model = model(0, true);
    // Also with every group, the details of the type and the changed list open.
    model.toggle_details(keys::TMODE_MODE.id);
    let mut drawn = vec![screen.settle(&mut model)];
    screen.open_groups(&mut model);
    drawn.push(screen.settle(&mut model));
    for query in ["latitude", "base"] {
        model.set_search(query.to_owned());
        drawn.push(screen.settle(&mut model));
    }
    model.set_search(String::new());
    // The factory dialog with its list: the memory kept for good holds the point.
    let values = ram(0, 2, true);
    let (mut kept, _) = loaded_with(|_| values.iter().map(|(id, raw)| (*id, *raw)).collect());
    kept.ask_defaults();
    kept.set_factory_point(true);
    let dialog = screen.settle(&mut kept);
    assert!(dialog.has("Stored base point"));
    assert!(dialog.has("Kind of movement"));
    drawn.push(dialog);
    assert!(drawn[0].has("A base point is stored in the receiver."));
    for drawn in drawn {
        assert!(!drawn.texts.is_empty());
        let nodes = drawn
            .nodes
            .iter()
            .flat_map(|(_, node)| [node.label(), node.value(), node.description()])
            .flatten();
        let texts = drawn.texts.iter().map(|(text, ..)| text.as_str());
        for text in texts.chain(nodes) {
            for digits in ["123456789", "000000005", "20.1234", "101234", "10.12"] {
                assert!(!text.contains(digits), "{digits} is shown");
            }
        }
    }
}

#[test]
fn the_factory_dialog_has_the_box_of_the_base_point() {
    let screen = Screen::new(SCREEN);
    let values = ram(2, 2, true);
    let (mut model, _) = loaded_with(|_| values.iter().map(|(id, raw)| (*id, *raw)).collect());
    model.ask_defaults();
    let drawn = screen.click(&mut model, "Delete the stored base point too");
    assert_eq!(model.factory_point().map(|(on, _)| on), Some(true));
    assert!(drawn.has("Deleted settings cannot be brought back."));
}

#[test]
fn an_empty_field_that_must_be_filled_is_listed_under_show() {
    let mut model = model(0, false);
    model.set_mode(KNOWN);
    model.set_only(true);
    let fields = super::shown(&model).map_or_else(Vec::new, |(_, fields)| fields);
    assert!(
        fields
            .iter()
            .any(|entry| entry.key.id == keys::TMODE_LAT.id)
    );
}

// "Show" leaves a field in while its text is typed, also at the value of now. A field
// keeps its text only while it has the focus, so the list is asked without a frame.
#[test]
fn a_field_of_the_card_that_is_typed_in_stays_under_show() {
    let mut model = model(2, true);
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    model.set_only(true);
    let listed = |model: &ConfigModel| {
        let fields = super::shown(model).map_or_else(Vec::new, |(_, fields)| fields);
        fields
            .iter()
            .any(|entry| entry.key.id == keys::TMODE_LON.id)
    };
    assert!(!listed(&model));
    model.set_field(keys::TMODE_LON.id, "-20.000000005");
    assert!(!model.is_changed(keys::TMODE_LON.id));
    assert!(listed(&model));
    model.leave_field(keys::TMODE_LON.id);
    assert!(!listed(&model));
}

#[test]
fn a_draft_of_one_receiver_is_not_seen_in_another() {
    let screen = Screen::new(TALL);
    let (mut one, mut other) = (model(2, true), model(2, true));
    one.set_field(keys::TMODE_LAT.id, "95x");
    assert!(screen.settle(&mut one).has("95x"));
    let drawn = screen.settle(&mut other);
    assert!(!drawn.has("95x"));
    assert!(drawn.has("-10.123456789"));
}

#[test]
fn the_card_fits_800_by_500_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for (mode, stored) in [(1, false), (2, true)] {
            let screen = Screen::new(SMALL);
            screen.ctx.set_theme(theme);
            let drawn = screen.settle(&mut model(mode, stored));
            assert!(drawn.has("Where is the base?"));
            assert!(drawn.has("Nothing changed"));
            for (text, rect, clip) in &drawn.texts {
                let inside = rect.left() >= clip.left() && rect.right() <= clip.right() + 1.0;
                assert!(inside && rect.right() <= SMALL.x, "{text} leaves the view");
            }
        }
    }
}

#[test]
fn a_base_with_no_stored_point_shows_empty_fields() {
    let screen = Screen::new(TALL);
    let mut model = read(&ram(2, 2, false)).0;
    model.set_named(keys::NAVSPG_DYNMODEL.id, 4).unwrap();
    model.set_field(keys::TMODE_LON.id, "");
    let drawn = screen.settle(&mut model);
    assert_eq!(model.field_text(keys::TMODE_LAT.id), "");
    assert!(!drawn.has("0.000000000"));
    assert!(drawn.has("Enter a number."));
    assert!(drawn.node("Undo Latitude").is_none());
    assert!(drawn.node("Undo Longitude").is_some());
}

#[test]
fn the_factory_dialog_with_its_list_fits_800_by_500_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let screen = Screen::new(SMALL);
        screen.ctx.set_theme(theme);
        let values = ram(2, 2, true);
        let (mut model, _) = loaded_with(|_| values.iter().map(|(id, raw)| (*id, *raw)).collect());
        model.ask_defaults();
        let drawn = screen.settle(&mut model);
        for part in [
            "Back to factory settings?",
            "Delete the stored base point too",
            "The stored base point stays",
            "Cancel",
        ] {
            let shown = drawn.texts.iter().find(|(text, ..)| text.contains(part));
            let (_, rect, _) = shown.unwrap_or_else(|| panic!("no {part}"));
            assert!(
                rect.top() >= 0.0 && rect.bottom() <= SMALL.y && rect.right() <= SMALL.x,
                "{part}: {rect:?}"
            );
        }
        assert!(drawn.has("Measurement rate"), "the list has rows");
    }
}
