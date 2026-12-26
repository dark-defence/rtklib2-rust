//! What the tab Difference and the tab of satellites, age and ratio show, read from the
//! painted frame. The numbers of the stored files are computed from their text with
//! 50-digit arithmetic.

use super::super::Tab;
use super::super::position::Relative;
use super::view::{found, row};
use super::*;

/// Draws frames until the difference has been taken, then two more.
pub(super) fn differ(
    ctx: &egui::Context,
    view: &mut PlotsView,
    files: &[PlotFile<'_>],
    size: egui::Vec2,
) -> Frame {
    view.tab = Tab::Difference;
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        frame(ctx, view, files, true, size, Vec::new());
        if !view.difference.computing() {
            break;
        }
        assert!(Instant::now() < end, "the work goes on");
        std::thread::sleep(Duration::from_millis(1));
    }
    frame(ctx, view, files, true, size, Vec::new());
    frame(ctx, view, files, true, size, Vec::new())
}

/// The last frame of the difference of the stored files `names`.
fn difference_of(names: &[&str]) -> (PlotsView, Frame) {
    let files = opened(names);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let last = differ(&ctx, &mut view, &plotted(&files), SCREEN);
    for clash in ID_CLASH_TEXTS {
        assert!(!last.text.contains(clash), "{}", last.text);
    }
    (view, last)
}

/// Picks `mean of each file` in the list of the tab; the frame after it is computed.
fn pick_mean(
    ctx: &egui::Context,
    view: &mut PlotsView,
    files: &[PlotFile<'_>],
    size: egui::Vec2,
) -> Frame {
    let last = differ(ctx, view, files, size);
    frame(ctx, view, files, true, size, click_on(&last, "none"));
    let open = frame(ctx, view, files, true, size, Vec::new());
    let picked = click_on(&open, "mean of each file");
    frame(ctx, view, files, true, size, picked);
    differ(ctx, view, files, size)
}

/// A click on the first text that is `label`.
pub(super) fn click_on(frame: &Frame, label: &str) -> Vec<egui::Event> {
    let all = found(frame);
    let pos = all.iter().find(|(text, _)| text == label);
    let pos = pos.expect("the label").1.center();
    let click = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(pos), click(true), click(false)]
}

#[test]
fn the_difference_shows_its_plots_numbers_and_count_of_moments() {
    let (_, last) = difference_of(&["rtk_gps_age", "rtk_gps_ar_cont"]);
    for text in [
        "Position",
        "Difference",
        "Satellites, ratio",
        "First",
        "Second",
        "Swap",
        "East (m), rtk_gps_age.pos minus rtk_gps_ar_cont.pos",
        "Up (m), rtk_gps_age.pos minus rtk_gps_ar_cont.pos",
        "115 of 115 moments are in both files. Largest time distance: 0 ms.",
        "Ground, grid",
    ] {
        assert!(last.text.contains(text), "{text}: {}", last.text);
    }
    assert!(!last.text.contains("a constant offset"), "{}", last.text);
    for text in ["Relative to", "none"] {
        assert!(last.text.contains(text), "{text}: {}", last.text);
    }
    assert_eq!(row(&last, "Pairs"), ["115"]);
    assert_eq!(row(&last, "Mean E"), ["-0.0464"]);
    assert_eq!(row(&last, "Std U"), ["1.4178"]);
    assert_eq!(row(&last, "Horizontal 95%"), ["0.6050"]);
}

#[test]
fn files_without_a_difference_say_why() {
    let (_, last) = difference_of(&["rtk_gps_age"]);
    let one = "Show two files to see their difference.";
    assert!(last.text.contains(one), "{}", last.text);
    let (_, last) = difference_of(&["spp_multi_str1", "rtk_gps_age"]);
    for text in [
        "The files have no moment in common.",
        "spp_multi_str1.pos: 2026-10-27 00:00:00.0 GPST to 2026-10-27 00:59:30.0 GPST",
        "rtk_gps_age.pos: 2005-04-02 00:00:00.0 GPST to 2005-04-02 00:57:00.0 GPST",
    ] {
        assert!(last.text.contains(text), "{text}: {}", last.text);
    }
    let (_, last) = difference_of(&["pos_form_enu_nobase", "pos_form_llh"]);
    let none = "These two files have no common place.";
    assert!(last.text.contains(none), "{}", last.text);
    let (_, last) = difference_of(&["pos_form_enu_nobase", "pos_form_enu_nobase"]);
    let same = "Both files must have the same base station. The files do not name it.";
    assert!(last.text.contains(same), "{}", last.text);
    let (_, last) = difference_of(&["pos_form_llh", "pos_form_geoid"]);
    let above = "pos_form_geoid.pos: heights above the geoid, no Up here.";
    assert!(last.text.contains(above), "{}", last.text);
    assert_eq!(row(&last, "Mean U"), ["none"]);
}

#[test]
fn names_stay_with_the_numbers_while_a_swap_or_a_removal_is_computed() {
    let files = opened(&["rtk_gps_age", "rtk_gps_ar_cont", "rtk_gps_mask"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let before = differ(&ctx, &mut view, &all, SCREEN);
    let title = "East (m), rtk_gps_age.pos minus rtk_gps_ar_cont.pos";
    assert!(before.text.contains(title), "{}", before.text);
    // The frame of the click starts the work and has no new result.
    let click = click_on(&before, "Swap");
    let next = frame(&ctx, &mut view, &all, true, SCREEN, click);
    assert!(
        view.difference.computing() && next.text.contains(title),
        "{}",
        next.text
    );
    let swapped = differ(&ctx, &mut view, &all, SCREEN);
    let other = "East (m), rtk_gps_ar_cont.pos minus rtk_gps_age.pos";
    assert!(swapped.text.contains(other), "{}", swapped.text);
    assert_eq!(row(&swapped, "Mean E"), ["0.0464"]);
    // The first file of the pair is removed.
    let left = [&all[0], &all[2]].map(|f| PlotFile {
        file: f.file,
        mark: f.mark,
        color: f.color,
    });
    let next = frame(&ctx, &mut view, &left, true, SCREEN, Vec::new());
    assert!(
        view.difference.computing() && next.text.contains(other),
        "{}",
        next.text
    );
    let after = differ(&ctx, &mut view, &left, SCREEN);
    assert!(!after.text.contains("rtk_gps_ar_cont"), "{}", after.text);
    // The second side keeps its file; the first one takes another file, not the same.
    let left_title = "East (m), rtk_gps_mask.pos minus rtk_gps_age.pos";
    assert!(after.text.contains(left_title), "{}", after.text);
}

#[test]
fn no_value_of_a_removed_file_is_kept() {
    let files = opened(&["rtk_gps_age", "rtk_gps_ar_cont"]);
    let all = plotted(&files);
    // Another tab, and the tab of the difference with one file left.
    for (tab, left) in [(Tab::Position, &all[1..]), (Tab::Difference, &all[..1])] {
        let ctx = egui::Context::default();
        let mut view = PlotsView::default();
        differ(&ctx, &mut view, &all, SCREEN);
        assert!(view.difference.holds_result());
        view.tab = tab;
        frame(&ctx, &mut view, left, true, SCREEN, Vec::new());
        assert!(!view.difference.holds_result(), "{tab:?}");
    }
}

#[test]
fn the_satellites_age_and_ratio_of_the_files() {
    let files = opened(&["pos_form_geoid", "rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView {
        tab: Tab::Values,
        ..PlotsView::default()
    };
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    for text in ["Satellites", "Age (s)", "Ratio"] {
        assert!(last.text.contains(text), "{text}: {}", last.text);
    }
    assert!(!last.text.contains("no such column"), "{}", last.text);
    let [satellites, age, _] = all[0].file.others();
    assert!(satellites.iter().all(|&n| n == 7.0) && age.contains(&-30.0));
    let [_, _, ratio] = all[1].file.others();
    let largest = ratio.iter().copied().fold(0.0, f64::max);
    assert!((largest - 419.1).abs() < 1e-3, "{largest}");
}

#[test]
fn a_column_that_no_file_has_is_said_to_be_missing() {
    let files = super::view::file_at("plain", &[(0, 1), (30, 1)]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView {
        tab: Tab::Values,
        ..PlotsView::default()
    };
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    // The file has the satellites, and neither age nor ratio.
    let [satellites, age, ratio] = all[0].file.others();
    assert!(satellites.len() == 2 && age.is_empty() && ratio.is_empty());
    let said = last.text.matches("The files have no such column.").count();
    assert_eq!(said, 2, "{}", last.text);
}

#[test]
fn each_tab_draws_in_both_themes_and_both_windows() {
    let small = egui::vec2(800.0, 500.0);
    for count in [0, 1, 2, 3] {
        let files = opened(&["rtk_gps_age", "rtk_gps_ar_cont", "rtk_gps_mask"][..count]);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            for size in [SCREEN, small] {
                for tab in [Tab::Position, Tab::Difference, Tab::Values] {
                    let ctx = egui::Context::default();
                    ctx.set_theme(theme);
                    let mut view = PlotsView {
                        tab,
                        ..PlotsView::default()
                    };
                    let all = plotted(&files);
                    let last = if tab == Tab::Difference && count > 0 {
                        differ(&ctx, &mut view, &all, size)
                    } else {
                        settled(&ctx, &mut view, &all, count > 0, size)
                    };
                    for clash in ID_CLASH_TEXTS {
                        assert!(!last.text.contains(clash), "{}", last.text);
                    }
                    if tab == Tab::Difference && count > 1 {
                        let mean = pick_mean(&ctx, &mut view, &all, size);
                        for clash in ID_CLASH_TEXTS {
                            assert!(!mean.text.contains(clash), "{}", mean.text);
                        }
                        assert!(mean.text.contains("mean of each file"), "{}", mean.text);
                        assert!(mean.text.contains("minus rtk_gps_ar_cont.pos"));
                    }
                    let expected = match (count, tab) {
                        (0, _) => "Open files...",
                        (1, Tab::Difference) => "Show two files",
                        (_, Tab::Difference) => "minus rtk_gps_ar_cont.pos",
                        (_, Tab::Position) => "East (m)",
                        (_, Tab::Values) => "Age (s)",
                    };
                    assert!(
                        last.text.contains(expected),
                        "{count} {tab:?}: {}",
                        last.text
                    );
                }
            }
        }
    }
}

#[test]
fn the_mean_of_each_file_is_a_choice_of_this_tab() {
    let files = opened(&["pos_form_enu_nobase", "pos_form_llh"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    // The tab Position has another choice than its first one.
    view.position.relative = Relative::FirstPoint;
    let none = differ(&ctx, &mut view, &all, SCREEN);
    assert!(none.text.contains("These two files have no common place."));
    // The value `none` is the start; the other one is picked from the list.
    let mean = pick_mean(&ctx, &mut view, &all, SCREEN);
    // The files are walked over by the work, not by the thread that draws.
    assert_eq!(super::super::difference::MEANS_HERE.get(), 0);
    for text in [
        "Relative to the mean of each file: a constant offset between the files does not show.",
        "Up (m), pos_form_enu_nobase.pos minus pos_form_llh.pos",
    ] {
        assert!(mean.text.contains(text), "{text}: {}", mean.text);
    }
    assert!(!mean.text.contains("same base station"), "{}", mean.text);
    assert_eq!(row(&mean, "Mean E"), ["0.0056"]);
    assert_eq!(row(&mean, "Mean U"), ["-0.0708"]);
    // The tab Position keeps its own choice.
    view.tab = Tab::Position;
    let position = settled(&ctx, &mut view, &all, true, SCREEN);
    let own = "first point of reference file";
    assert!(position.text.contains(own), "{}", position.text);
    assert!(
        !position.text.contains("mean of each file"),
        "{}",
        position.text
    );
    frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    let mean = differ(&ctx, &mut view, &all, SCREEN);
    frame(
        &ctx,
        &mut view,
        &all,
        true,
        SCREEN,
        click_on(&mean, "mean of each file"),
    );
    let open = frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    frame(&ctx, &mut view, &all, true, SCREEN, click_on(&open, "none"));
    let again = differ(&ctx, &mut view, &all, SCREEN);
    assert!(again.text.contains("These two files have no common place."));
    assert!(!again.text.contains("a constant offset"), "{}", again.text);
}

#[test]
fn back_at_none_the_numbers_are_those_of_before() {
    let files = opened(&["rtk_gps_age", "rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let before = differ(&ctx, &mut view, &all, SCREEN);
    frame(
        &ctx,
        &mut view,
        &all,
        true,
        SCREEN,
        click_on(&before, "none"),
    );
    let open = frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    let picked = click_on(&open, "mean of each file");
    frame(&ctx, &mut view, &all, true, SCREEN, picked);
    let mean = differ(&ctx, &mut view, &all, SCREEN);
    assert!(
        row(&mean, "Mean E") != row(&before, "Mean E"),
        "{}",
        mean.text
    );
    frame(
        &ctx,
        &mut view,
        &all,
        true,
        SCREEN,
        click_on(&mean, "mean of each file"),
    );
    let open = frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    frame(&ctx, &mut view, &all, true, SCREEN, click_on(&open, "none"));
    let again = differ(&ctx, &mut view, &all, SCREEN);
    for name in ["Pairs", "Mean E", "Std U", "RMS N", "Horizontal 95%"] {
        assert_eq!(row(&again, name), row(&before, name), "{name}");
    }
}
