//! Tests of the work of the view Plots and of its texts on the stored output of
//! RTKLIB-EX in `testdata/reference/`.

use std::time::{Duration, Instant};

use super::*;
use crate::layers::Mark;
use crate::open::Files;
use crate::open::tests::opened;
use crate::panels::plots::table::column;

/// The open files of `files` with a made-up look.
fn plotted(files: &Files) -> Vec<PlotFile<'_>> {
    files
        .open_files()
        .map(|file| PlotFile {
            file,
            mark: Mark::Circle,
            color: egui::Color32::RED,
        })
        .collect()
}

/// Runs the work of `position` to its end.
fn settle(position: &mut Position, files: &[PlotFile<'_>]) {
    let ctx = egui::Context::default();
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        position.update(&ctx, files);
        if !position.computing() {
            return;
        }
        assert!(Instant::now() < end, "the work goes on");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn settled(position: &mut Position, files: &Files) {
    settle(position, &plotted(files));
}

#[test]
fn the_95_percent_distance_of_the_own_mean_is_the_spread_of_the_file() {
    let files = opened(&["rtk_gps_age", "spp_multi_str1", "pos_form_geoid"]);
    let mut position = Position::default();
    settled(&mut position, &files);
    for open in files.open_files() {
        let summary = position
            .entry(open.number())
            .and_then(|e| e.numbers.summary);
        let got = summary.expect("numbers").horizontal_95;
        let spread = open.file().spread_m.expect("a spread");
        assert_eq!(got.to_bits(), spread.to_bits(), "{}", open.name());
    }
}

// The numbers of the two files, with 4 decimals.
#[test]
fn the_table_says_the_numbers_with_four_decimals() {
    let files = opened(&["rtk_multi_ar_cont", "pos_form_enu_nobase"]);
    let mut position = Position::default();
    settled(&mut position, &files);
    let columns: Vec<_> = files
        .open_files()
        .map(|open| column(&position.entry(open.number()).expect("an entry").numbers))
        .collect();
    assert_eq!(
        columns[0],
        [
            "120", "98.3 %", "0.0000", "0.0000", "0.0000", "0.0478", "0.0031", "0.0125", "0.0476",
            "0.0031", "0.0124", "0.0068"
        ]
    );
    assert_eq!(columns[1][0], "5");
    assert_eq!(columns[1][1], "60.0 %");
    // About a reference that has no place for the other file, only the counts stay.
    position.relative = Relative::ReferenceMean;
    settled(&mut position, &files);
    let other = files.open_files().nth(1).expect("two files").number();
    let none = column(&position.entry(other).expect("an entry").numbers);
    assert_eq!(none[..2], ["5", "60.0 %"]);
    assert!(none[2..].iter().all(|text| text == "none"), "{none:?}");
}

#[test]
fn a_file_above_the_geoid_says_why_it_has_no_up() {
    let files = opened(&["pos_form_llh", "pos_form_geoid"]);
    let shown = plotted(&files);
    let mut position = Position {
        relative: Relative::ReferenceMean,
        ..Position::default()
    };
    settle(&mut position, &shown);
    let expected = [
        "pos_form_geoid.pos: heights above the geoid, no Up here. East and north \
                     can move by up to 2 cm for each km from the reference.",
    ];
    assert_eq!(position.notes(&shown), expected);
    // The same when the file above the geoid is the reference.
    position.reference = Some(shown[1].file.number());
    settle(&mut position, &shown);
    assert_eq!(position.notes(&shown), expected);
    let geoid_up = position.entry(shown[0].file.number()).expect("an entry");
    assert!(geoid_up.numbers.summary.expect("numbers").mean[2].is_nan());
}

#[test]
fn a_file_with_no_base_station_says_why_it_shows_nothing() {
    let files = opened(&["pos_form_llh", "pos_form_enu_nobase"]);
    let shown = plotted(&files);
    let mut position = Position {
        relative: Relative::ReferenceMean,
        ..Position::default()
    };
    let unplaced =
        |name: &str| format!("{name}: the file names no base station, so its place is not known.");
    settle(&mut position, &shown);
    assert_eq!(
        position.notes(&shown),
        [unplaced("pos_form_enu_nobase.pos")]
    );
    assert_eq!(
        position.origin_text(&shown),
        "Relative to the mean of pos_form_llh.pos."
    );
    // With that file as the reference the other one shows nothing, for the same reason.
    position.reference = Some(shown[1].file.number());
    settle(&mut position, &shown);
    assert_eq!(
        position.notes(&shown),
        [unplaced("pos_form_enu_nobase.pos")]
    );
    let series = shown[0].file.series();
    assert!(position.values(shown[0].file.number(), series).is_none());
}

#[test]
fn the_typed_place_starts_at_the_mean_and_keeps_the_last_good_one() {
    let files = opened(&["rtk_multi_ar_cont"]);
    let shown = plotted(&files);
    let number = shown[0].file.number();
    let mut position = Position::default();
    settle(&mut position, &shown);
    position.relative = Relative::Typed;
    settle(&mut position, &shown);
    // The fields hold the mean, so the distances about it are those about the own mean.
    let h95 = |p: &Position| p.entry(number).and_then(|e| e.numbers.summary).unwrap();
    assert!((h95(&position).horizontal_95 - 0.006787).abs() < 1e-3);
    position.edited = true;
    position.text = ["-35.3155258", "149.0100555", "799.84"].map(str::to_owned);
    settle(&mut position, &shown);
    assert!((h95(&position).horizontal_95 - 0.008478).abs() < 1e-6);
    // A wrong or an empty field keeps the last good place.
    for wrong in ["91", "", "x", "NaN"] {
        position.text[0] = wrong.to_owned();
        settle(&mut position, &shown);
        assert!(
            (h95(&position).horizontal_95 - 0.008478).abs() < 1e-6,
            "{wrong}"
        );
    }
}

#[test]
fn the_fields_take_numbers_in_their_ranges_only() {
    for (text, field, value) in [
        ("90", 0, Some(90.0)),
        ("-90.0001", 0, None),
        ("180", 1, Some(180.0)),
        ("181", 1, None),
        (" -10000 ", 2, Some(-10_000.0)),
        ("100000.5", 2, None),
        ("inf", 2, None),
        ("", 0, None),
    ] {
        assert_eq!(parsed(text, field), value, "{text:?} {field}");
    }
}

#[test]
fn a_hidden_reference_file_gives_way_to_the_first_shown_one() {
    let files = opened(&["rtk_gps_age", "rtk_gps_ar_cont"]);
    let shown = plotted(&files);
    let second = shown[1].file.number();
    let position = Position {
        reference: Some(second),
        ..Position::default()
    };
    assert_eq!(position.reference_of(&shown), second);
    assert_eq!(position.reference_of(&shown[..1]), shown[0].file.number());
}

// `pos_form_geoid` has heights above the geoid (mean 33.9993 m), `pos_form_llh` above
// the ellipsoid (mean 70.4768 m): the one must not become the height of a point for the
// other.
#[test]
fn a_typed_point_takes_no_height_from_heights_above_the_geoid() {
    let files = opened(&["pos_form_llh", "pos_form_geoid"]);
    let numbers: Vec<u64> = files.open_files().map(|file| file.number()).collect();
    let mut position = Position {
        relative: Relative::Typed,
        reference: Some(numbers[0]),
        ..Position::default()
    };
    settled(&mut position, &files);
    settled(&mut position, &files);
    assert!(
        position.text[2].starts_with("70.4"),
        "{:?}",
        position.text[2]
    );
    assert!(
        position
            .entry(numbers[0])
            .expect("an entry")
            .numbers
            .summary
            .is_some()
    );
    // The other file becomes the reference: the height goes, and the point with it.
    position.reference = Some(numbers[1]);
    settled(&mut position, &files);
    settled(&mut position, &files);
    assert!(!position.text[0].is_empty() && !position.text[1].is_empty());
    assert_eq!(position.text[2], "");
    for number in numbers {
        let entry = position.entry(number).expect("an entry");
        assert!(entry.numbers.summary.is_none());
    }
    let notes = position.notes(&plotted(&files));
    assert_eq!(notes, ["Type a latitude, a longitude and a height."]);
}

#[test]
fn a_result_takes_the_text_of_a_failed_run_away() {
    let files = opened(&["pos_form_llh"]);
    let mut position = Position::default();
    settled(&mut position, &files);
    let key = position.outcome().expect("a result").0.clone();
    position.failed = Some(key);
    position.relative = Relative::FirstPoint;
    settled(&mut position, &files);
    assert!(position.failed.is_none());
}

#[test]
fn a_return_to_a_held_result_takes_the_text_of_a_failed_run_away() {
    let files = opened(&["pos_form_llh"]);
    let mut position = Position::default();
    settled(&mut position, &files);
    let mut other = position.outcome().expect("a result").0.clone();
    other.origin = Origin::FirstPoint;
    position.failed = Some(other);
    position.update(&egui::Context::default(), &plotted(&files));
    assert!(position.failed.is_none() && !position.computing());
}
