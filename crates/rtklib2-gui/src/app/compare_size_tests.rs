//! Draw tests of the size of the card of the comparison when its content changes while it
//! is open.
//!
//! Each assert message starts with the id of its check; search the id in this file to
//! find the check.

use eframe::egui;

use super::compare_tests::{Made, card_texts, compared, fast, keep, open_made, slow};
use super::time_tests::{HIGH, frame_clipped, frame_sized, shown};
use super::*;
use crate::track::TrackOrigin;

/// The button under the rows.
const BUTTON: &str = "Known point...";

/// The start of the note under the rows.
const NOTE: &str = "Distances between tracks";

/// A track 3 m east of [`fast`] with an epoch at each whole second.
fn beside(name: &str) -> Made<'_> {
    let at = |i: i32| (f64::from(i), [3.0, f64::from(10 * i), 0.0]);
    (name, false, (0..=10).map(at).collect())
}

/// The box of the card after some frames.
fn card_box(app: &mut App) -> egui::Rect {
    shown(app, HIGH);
    app.map.card.as_ref().expect("a card").0
}

/// The text that starts with `start` lies whole in the card and in what is painted.
fn whole(app: &mut App, check: &str, start: &str) {
    shown(app, HIGH);
    let card = app.map.card.as_ref().expect("a card").0;
    let painted = frame_clipped(app, HIGH, Vec::new());
    let found = painted.iter().find_map(|one| match &one.shape {
        egui::Shape::Text(text)
            if text.galley.text().starts_with(start) && card.contains(text.pos) =>
        {
            let place = text.galley.rect.translate(text.pos.to_vec2());
            Some((place, one.clip_rect))
        }
        _ => None,
    });
    let (place, clip) = found.unwrap_or_else(|| panic!("{check} {start} is not drawn"));
    assert!(
        card.contains_rect(place),
        "{check} {start}: {place:?} {card:?}"
    );
    assert!(
        clip.contains_rect(place),
        "{check} {start}: {place:?} {clip:?}"
    );
}

// A third track that comes while the card is open makes it higher; it gets lower again
// when the track is hidden.
#[test]
fn the_card_grows_with_a_track_and_shrinks_without_it() {
    let mut app = compared(&[fast(), slow()]);
    keep(&mut app, 3.0);
    let two = card_box(&mut app);
    open_made(&mut app, &[beside("third")]);
    let three = card_box(&mut app);
    assert!(three.height() > two.height() + 10.0, "S1 {two:?} {three:?}");
    whole(&mut app, "S1", BUTTON);
    whole(&mut app, "S1", NOTE);
    whole(&mut app, "S1", "third.pos");
    assert_eq!(card_box(&mut app), three, "S1 the size holds");
    let number = app.files.rows().nth(2).expect("a row").number();
    app.layers.hide(TrackOrigin::File(number));
    let again = card_box(&mut app);
    assert!(
        (again.height() - two.height()).abs() < 0.5,
        "S2 {two:?} {again:?}"
    );
    whole(&mut app, "S2", BUTTON);
    whole(&mut app, "S2", NOTE);
}

// The line that says that the reference has no position comes while the card is open.
#[test]
fn the_card_grows_with_the_line_of_a_reference_without_a_position() {
    let at = |i: i32| (f64::from(i), [0.0, f64::from(10 * i), 0.0]);
    let gap = (0..=10).filter(|i| !(4..=6).contains(i)).map(at).collect();
    let mut app = compared(&[("gap", false, gap), slow()]);
    keep(&mut app, 2.0);
    let before = card_box(&mut app);
    keep(&mut app, 5.0);
    let after = card_box(&mut app);
    let line = "gap.pos has no position at this moment.";
    let (_, shapes) = shown(&mut app, HIGH);
    let words = card_texts(&app, &shapes);
    assert!(words.iter().any(|one| one.0 == line), "S3 {words:?}");
    assert!(
        after.height() > before.height() + 10.0,
        "S3 {before:?} {after:?}"
    );
    whole(&mut app, "S3", BUTTON);
    whole(&mut app, "S3", NOTE);
}

// Many tracks that come while the card is open take it to 60 % of the height of the map
// and no further; the rows scroll and the head stays.
#[test]
fn a_grown_card_stops_at_its_part_of_the_map() {
    let mut app = compared(&[fast(), slow()]);
    keep(&mut app, 3.0);
    card_box(&mut app);
    let names: Vec<String> = (1..=30).map(|i| format!("t{i:02}")).collect();
    let more: Vec<Made<'_>> = names.iter().map(|name| beside(name)).collect();
    open_made(&mut app, &more);
    let card = card_box(&mut app);
    let map = app.map.rect().expect("a map");
    let most = 0.6 * map.height();
    assert!(card.height() <= most + 1.0, "S4 {card:?} {map:?}");
    assert!(card.height() >= most - 25.0, "S4 {card:?} {map:?}");
    whole(&mut app, "S4", "Metres at this moment");
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -5000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    let over = egui::Event::PointerMoved(card.center());
    frame_sized(&mut app, HIGH, vec![over, wheel]);
    for _ in 0..40 {
        frame_sized(&mut app, HIGH, Vec::new());
    }
    whole(&mut app, "S4", BUTTON);
    whole(&mut app, "S4", "Metres at this moment");
}

// The card of one track is narrow and low. A second track with a long name makes it wider
// and higher while it is open.
#[test]
fn the_card_grows_to_the_side_with_a_second_track() {
    let mut app = compared(&[fast()]);
    keep(&mut app, 3.0);
    let before = card_box(&mut app);
    let name = "a_longer_name_of_a_file";
    open_made(&mut app, &[beside(name)]);
    let after = card_box(&mut app);
    assert!(
        after.width() > before.width() + 100.0,
        "S5 {before:?} {after:?}"
    );
    assert!(
        after.height() > before.height() + 20.0,
        "S5 {before:?} {after:?}"
    );
    let name = format!("{name}.pos");
    for text in [name.as_str(), "Own estimate", "Ellipses", BUTTON, NOTE] {
        whole(&mut app, "S5", text);
    }
}
