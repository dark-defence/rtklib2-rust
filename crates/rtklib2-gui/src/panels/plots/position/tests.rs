//! Tests of the work of the view Plots and of its texts on the stored output of
//! RTKLIB-EX in `testdata/reference/`.

use std::time::{Duration, Instant};

use super::*;
use crate::layers::Mark;
use crate::open::Files;
use crate::open::tests::opened;
use crate::panels::plots::table::column;
use crate::series::origin::TypedPlace;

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

/// A made-up known point near the stored files.
fn point(height_m: Option<f64>) -> Option<TypedPlace> {
    Some(TypedPlace {
        latitude_deg: -35.315_525_8,
        longitude_deg: 149.010_055_5,
        height_m,
    })
}

// The mean and the 95% distance of the single point solution of the stored files about
// the known point, from the positions that RTKLIB-EX printed.
#[test]
fn the_known_point_gives_the_numbers_of_the_stored_file() {
    let files = opened(&["spp_multi_str1"]);
    let number = files.open_files().next().expect("a file").number();
    let mut position = Position {
        relative: Relative::Known,
        point: point(Some(799.84)),
        ..Position::default()
    };
    settled(&mut position, &files);
    let got = position
        .entry(number)
        .and_then(|e| e.numbers.summary)
        .expect("numbers");
    for (got, wanted) in got.mean.iter().zip([0.781_725, -0.526_734, -1.790_230]) {
        assert!((got - wanted).abs() < 1e-6, "{got} {wanted}");
    }
    assert!((got.horizontal_95 - 1.109_965).abs() < 1e-6);
    assert_eq!(position.notes(&plotted(&files)), [] as [String; 0]);
}

#[test]
fn a_known_point_without_a_height_gives_no_up_and_says_why() {
    let files = opened(&["spp_multi_str1"]);
    let shown = plotted(&files);
    let number = shown[0].file.number();
    let mut position = Position {
        relative: Relative::Known,
        point: point(None),
        ..Position::default()
    };
    settle(&mut position, &shown);
    let got = position
        .entry(number)
        .and_then(|e| e.numbers.summary)
        .expect("numbers");
    assert!(got.mean[2].is_nan(), "{:?}", got.mean);
    assert!((got.horizontal_95 - 1.109_965).abs() < 1e-5);
    let series = shown[0].file.series();
    let values = position.values(number, series).expect("values").0;
    assert!(values[2].iter().all(|up| up.is_nan()));
    assert_eq!(
        position.notes(&shown),
        ["The known point has no height, no Up here."]
    );
}

// Heights above the geoid and the ellipsoid height of the point give no Up.
#[test]
fn a_file_above_the_geoid_has_no_up_about_the_known_point() {
    let files = opened(&["pos_form_geoid"]);
    let shown = plotted(&files);
    let mut position = Position {
        relative: Relative::Known,
        point: point(Some(799.84)),
        ..Position::default()
    };
    settle(&mut position, &shown);
    let notes = position.notes(&shown);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].starts_with("pos_form_geoid.pos: heights above the geoid"));
}

#[test]
fn without_a_known_point_the_note_says_so_and_a_new_point_computes_again() {
    let files = opened(&["pos_form_llh"]);
    let shown = plotted(&files);
    let number = shown[0].file.number();
    let mut position = Position {
        relative: Relative::Known,
        ..Position::default()
    };
    settle(&mut position, &shown);
    assert_eq!(position.notes(&shown), ["There is no known point."]);
    assert!(position.values(number, shown[0].file.series()).is_none());
    assert_eq!(position.origin_text(&shown), "Relative to the known point.");
    position.point = point(Some(70.0));
    settle(&mut position, &shown);
    assert!(position.values(number, shown[0].file.series()).is_some());
    // The same point keeps its numbers; another one forgets them at once.
    position.set_point(point(Some(70.0)));
    assert!(position.values(number, shown[0].file.series()).is_some());
    position.set_point(point(Some(71.0)));
    assert!(position.values(number, shown[0].file.series()).is_none());
    settle(&mut position, &shown);
    assert!(position.values(number, shown[0].file.series()).is_some());
    position.set_point(None);
    settle(&mut position, &shown);
    assert!(position.values(number, shown[0].file.series()).is_none());
}

// The view was left while the work about one point ran, and the point changed: its
// result is never taken.
#[test]
fn work_about_an_old_point_is_dropped_with_it() {
    let files = opened(&["pos_form_llh"]);
    let shown = plotted(&files);
    let number = shown[0].file.number();
    let mut position = Position {
        relative: Relative::Known,
        ..Position::default()
    };
    position.set_point(point(Some(70.0)));
    position.update(&egui::Context::default(), &shown);
    assert!(position.computing(), "the work runs");
    position.set_point(point(Some(70.0)));
    assert!(position.computing(), "for the same point it goes on");
    position.set_point(point(Some(71.0)));
    assert!(!position.computing(), "for another one it is dropped");
    assert!(position.values(number, shown[0].file.series()).is_none());
    settle(&mut position, &shown);
    assert!(position.values(number, shown[0].file.series()).is_some());
}

#[test]
fn new_work_takes_the_text_of_a_failed_run_of_other_choices_away() {
    let files = opened(&["pos_form_llh"]);
    let mut position = Position::default();
    settled(&mut position, &files);
    position.failed = Some(position.outcome().expect("a result").0.clone());
    position.relative = Relative::FirstPoint;
    position.update(&egui::Context::default(), &plotted(&files));
    assert!(position.computing());
    assert!(position.failed.is_none());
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
