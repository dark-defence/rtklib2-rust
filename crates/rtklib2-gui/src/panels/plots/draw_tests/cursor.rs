//! The line of the cursor, its values and its marks, read from the painted frame. The
//! pointer goes to the place of a time, which is taken from the edges of the East plot:
//! they are the first time of the files and the last one.

use super::super::Tab;
use super::difference::differ;
use super::view::{file_at, files_at, files_in_tenths, found, side_left};
use super::*;

/// Two files of 40 epochs one second apart; the second starts 10 s after the first.
fn two_starts() -> Files {
    let epochs = |start: usize| -> Vec<(usize, u8)> {
        (start..start + 40).map(|second| (second, 1)).collect()
    };
    files_at(&[("early", &epochs(0)), ("late", &epochs(10))])
}

/// Moves the pointer over the East plot to the time `at` of files that go from `first`
/// to `last` (s), and draws until the view follows.
fn point_at(
    ctx: &egui::Context,
    view: &mut PlotsView,
    files: &[PlotFile<'_>],
    at: f32,
    [first, last]: [f32; 2],
) -> Frame {
    settled(ctx, view, files, true, SCREEN);
    let [left, right] = view.edges();
    let x = left + (at - first) / (last - first) * (right - left);
    let moved = egui::Event::PointerMoved(egui::pos2(x, ON_A_PLOT.y));
    frame(ctx, view, files, true, SCREEN, vec![moved]);
    settled(ctx, view, files, true, SCREEN)
}

/// The time of the cursor, in s from the midnight of the files.
fn moment(view: &PlotsView, files: &[PlotFile<'_>]) -> f64 {
    view.cursor.at().expect("a moment") - files[0].file.series().midnight
}

/// The heights at which a vertical line of the colour of the cursor was painted.
fn cursor_lines(frame: &Frame, color: Color32) -> Vec<f32> {
    fn walk(shape: &Shape, color: Color32, out: &mut Vec<f32>) {
        match shape {
            Shape::LineSegment { points, stroke }
                if points[0].x == points[1].x
                    && points[0].x < side_left()
                    && stroke.color == color =>
            {
                out.push(points[0].y.min(points[1].y));
            }
            Shape::Path(path)
                if path.points.len() == 2
                    && path.points[0].x == path.points[1].x
                    && path.points[0].x < side_left() =>
            {
                if matches!(path.stroke.color, ColorMode::Solid(c) if c == color) {
                    out.push(path.points[0].y.min(path.points[1].y));
                }
            }
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, color, out)),
            _ => (),
        }
    }
    let mut out = Vec::new();
    frame
        .shapes
        .iter()
        .for_each(|c| walk(&c.shape, color, &mut out));
    out
}

/// The large marks with a rim in the ground plot.
fn rims(frame: &Frame) -> usize {
    fn walk(shape: &Shape, count: &mut usize) {
        match shape {
            Shape::Circle(circle) if circle.stroke.width == 1.5 => {
                *count += usize::from(circle.center.x > side_left());
            }
            Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, count)),
            _ => (),
        }
    }
    let mut count = 0;
    frame.shapes.iter().for_each(|c| walk(&c.shape, &mut count));
    count
}

#[test]
fn the_line_values_and_marks_stand_at_the_epochs_of_one_moment() {
    let files = two_starts();
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let last = point_at(&ctx, &mut view, &all, 20.2, [0.0, 49.0]);
    assert_eq!(moment(&view, &all), 20.0);
    let color = ctx.global_style().visuals.weak_text_color();
    assert_eq!(cursor_lines(&last, color).len(), 3);
    // At 20 s the early file is at its epoch 20 and the late one at its epoch 10.
    let [early, late] = [&all[0], &all[1]].map(|f| f.file.series());
    // East and up are the same at every epoch, so their offsets are zero but for
    // rounding, of either sign.
    let north = [early.north[20], late.north[10]].map(|value| format!("{value:.3}"));
    for text in north.iter().map(String::as_str).chain(["0.000"]) {
        assert!(
            found(&last).iter().any(|(t, _)| t == text),
            "{text}: {}",
            last.text
        );
    }
    assert!(
        found(&last).iter().all(|(t, _)| t != "-0.000"),
        "{}",
        last.text
    );
    assert!(format!("{:.3}", late.north[10]) != format!("{:.3}", late.north[20]));
    assert_eq!(rims(&last), 2);
    for text in [
        "2005-04-02 00:00:20.0 GPST",
        "early.pos: fix",
        "late.pos: fix",
    ] {
        assert!(last.text.contains(text), "{text}: {}", last.text);
    }
}

#[test]
fn between_epochs_and_in_a_gap_the_moment_is_an_epoch() {
    // Six epochs, so that no offset of north from their mean is zero.
    let epochs = [(0, 1), (30, 1), (60, 2), (660, 5), (675, 5), (690, 5)];
    let files = file_at("gap", &epochs);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    // A little before and after the middle of two epochs, and in the long gap.
    for (at, epoch, number) in [
        (43.0, 30.0, 1),
        (47.0, 60.0, 2),
        (300.0, 60.0, 2),
        (450.0, 660.0, 3),
    ] {
        let last = point_at(&ctx, &mut view, &all, at, [0.0, 690.0]);
        assert_eq!(moment(&view, &all), epoch, "{at}");
        let north = format!("{:.3}", all[0].file.series().north[number]);
        assert!(
            found(&last).iter().any(|(t, _)| *t == north),
            "{}",
            last.text
        );
    }
}

#[test]
fn the_moment_stays_and_the_values_go_with_their_file() {
    let files = two_starts();
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    point_at(&ctx, &mut view, &all, 45.0, [0.0, 49.0]);
    assert_eq!(moment(&view, &all), 45.0);
    let gone = vec![egui::Event::PointerGone];
    frame(&ctx, &mut view, &all, true, SCREEN, gone);
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    assert_eq!(moment(&view, &all), 45.0);
    assert!(last.text.contains("late.pos: fix"), "{}", last.text);
    // Only the late file has this moment: without it there is no line.
    let color = ctx.global_style().visuals.weak_text_color();
    let last = settled(&ctx, &mut view, &all[..1], true, SCREEN);
    assert!(cursor_lines(&last, color).is_empty());
    assert!(
        !last.text.contains("GPST  ") && !last.text.contains("00:00:45.0"),
        "{}",
        last.text
    );
    // Without the early file the late one keeps its values.
    let last = settled(&ctx, &mut view, &all[1..], true, SCREEN);
    assert!(last.text.contains("late.pos: fix") && !last.text.contains("early.pos"));
    settled(&ctx, &mut view, &[], false, SCREEN);
    assert!(view.cursor.at().is_none());
}

#[test]
fn the_cursor_stands_in_the_other_tabs_at_the_same_moment() {
    let files = two_starts();
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    point_at(&ctx, &mut view, &all, 20.0, [0.0, 49.0]);
    let color = ctx.global_style().visuals.weak_text_color();
    let gone = vec![egui::Event::PointerGone];
    frame(&ctx, &mut view, &all, true, SCREEN, gone);
    view.tab = Tab::Values;
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    assert_eq!(cursor_lines(&last, color).len(), 3);
    // Both files have 9 satellites in each line.
    let nines = found(&last).iter().filter(|(t, _)| t == "9").count();
    assert!(nines >= 2, "{}", last.text);
    let last = differ(&ctx, &mut view, &all, SCREEN);
    assert_eq!(cursor_lines(&last, color).len(), 3);
    assert!(last.text.contains("00:00:20.0 GPST"), "{}", last.text);
}

#[test]
fn in_the_difference_the_pointer_snaps_to_the_epochs_of_its_two_files() {
    let every = |step: usize| -> Vec<(usize, u8)> {
        (0..=60).step_by(step).map(|second| (second, 1)).collect()
    };
    let files = files_at(&[
        ("one", &every(10)),
        ("two", &every(10)),
        ("fast", &every(1)),
    ]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    // The edges of the plots are those of the tab Position, at the same times.
    settled(&ctx, &mut view, &all, true, SCREEN);
    let [left, right] = view.edges();
    differ(&ctx, &mut view, &all, SCREEN);
    let x = left + 24.0 / 60.0 * (right - left);
    let moved = egui::Event::PointerMoved(egui::pos2(x, ON_A_PLOT.y));
    frame(&ctx, &mut view, &all, true, SCREEN, vec![moved]);
    let last = differ(&ctx, &mut view, &all, SCREEN);
    assert_eq!(moment(&view, &all), 20.0);
    assert!(last.text.contains("00:00:20.0 GPST"), "{}", last.text);
}

// The third file owns the moment of the cursor: the first file of the pair has no epoch
// within the step of that file.
#[test]
fn a_faster_third_file_does_not_take_the_value_of_the_difference() {
    // Latitude grows by 1e-6 degrees for each line of a file.
    let every = |first: usize, step: usize, count: usize| -> Vec<(usize, u8)> {
        (0..count).map(|i| (first + i * step, 1)).collect()
    };
    let files = files_in_tenths(&[
        ("fast", every(0, 1, 401)),
        ("first", every(0, 10, 41)),
        ("second", every(53, 10, 35)),
    ]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    view.difference.picked = [1, 2].map(|at| Some(all[at].file.number()));
    differ(&ctx, &mut view, &all, SCREEN);
    let series = all[2].file.series();
    view.cursor.keep(series.midnight + series.times[15]);
    let last = differ(&ctx, &mut view, &all, SCREEN);
    assert!(last.text.contains("00:00:20.3 GPST"), "{}", last.text);
    // Line 20 of the first file minus line 15 of the second one: 5e-6 degrees north.
    let north = found(&last).iter().filter(|(t, _)| t == "0.555").count();
    assert_eq!(north, 1, "{}", last.text);
}

#[test]
fn long_names_in_a_title_are_cut_before_the_value_of_the_cursor() {
    let epochs = [(0, 1), (10, 1), (20, 1), (30, 1)];
    let long = "a_very_long_name_of_a_solution_file_from_the_rover";
    let names = [format!("{long}_one"), format!("{long}_two")];
    let files = files_at(&[(&names[0], &epochs), (&names[1], &epochs)]);
    let all = plotted(&files);
    let size = egui::vec2(800.0, 500.0);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    differ(&ctx, &mut view, &all, size);
    let series = all[0].file.series();
    view.cursor.keep(series.midnight + series.times[1]);
    let last = differ(&ctx, &mut view, &all, size);
    let texts = found(&last);
    let (title, place) = texts
        .iter()
        .find(|(text, _)| text.starts_with("East (m), "))
        .expect("a title");
    // Both names are cut and both are still told apart by their ends.
    assert_eq!(title.matches("...").count(), 2, "{title}");
    assert!(title.contains("_one.pos") && title.ends_with("_two.pos"));
    let value = texts
        .iter()
        .find(|(text, at)| text == "0.000" && (at.top() - place.top()).abs() < 1.0)
        .expect("the value beside the title");
    assert!(place.right() < value.1.left(), "{place:?} {value:?}");
}
