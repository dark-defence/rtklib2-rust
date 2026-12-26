//! A word of a row of choices and its box stand in the same row, whatever the width of
//! the window. Read from the painted frame.

use super::view::found;
use super::*;

/// Widths of the window in points: the narrowest, the widest and many between.
fn widths() -> impl Iterator<Item = f32> {
    (800..=1280).step_by(4).map(|width| width as f32)
}

/// The middle height of the only text that begins with `text`.
fn height_of(frame: &Frame, text: &str) -> f32 {
    let all = found(frame);
    let first = all.iter().find(|(seen, _)| seen == text);
    first
        .unwrap_or_else(|| panic!("no {text}: {}", frame.text))
        .1
        .center()
        .y
}

fn assert_together(tab: Tab, relative: Relative, pairs: &[(&str, &str)]) {
    let files = opened(&["spp_multi_str1", "rtk_gps_age"]);
    let all = plotted(&files);
    for width in widths() {
        let ctx = egui::Context::default();
        let mut view = PlotsView {
            tab,
            ..PlotsView::default()
        };
        view.position.relative = relative;
        let last = settled(&ctx, &mut view, &all, true, egui::vec2(width, 500.0));
        for (word, boxed) in pairs {
            let apart = height_of(&last, word) - height_of(&last, boxed);
            assert!(apart.abs() < 3.0, "{width} {word}: {apart}");
        }
    }
}

#[test]
fn a_word_and_its_box_of_the_tab_position_share_a_row() {
    assert_together(
        Tab::Position,
        Relative::FirstPoint,
        &[
            ("Relative to", "first point of reference file"),
            ("Colour", "by file"),
            ("Reference file", "spp_multi_str1.pos"),
        ],
    );
}

#[test]
fn a_word_and_its_box_of_the_tab_difference_share_a_row() {
    assert_together(
        Tab::Difference,
        Relative::EachMean,
        &[
            ("First", "spp_multi_str1.pos"),
            ("Second", "rtk_gps_age.pos"),
            ("Relative to", "none"),
        ],
    );
}

#[test]
fn a_word_and_its_box_share_a_row_with_no_reference_file() {
    assert_together(
        Tab::Position,
        Relative::EachMean,
        &[("Relative to", "mean of each file"), ("Colour", "by file")],
    );
}
