//! What the view shows after the user hides or removes a file and zooms, and what stands
//! in the strips and in the table. All of it is read from the painted frame.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::table::ROWS;
use super::*;
use crate::track::TrackOrigin;

/// All texts of a frame with their places.
pub(super) fn found(frame: &Frame) -> Vec<(String, egui::Rect)> {
    let mut out = Vec::new();
    frame.shapes.iter().for_each(|c| texts(&c.shape, &mut out));
    out
}

/// The left edge of the column beside the plots in the made-up window.
pub(super) fn side_left() -> f32 {
    SCREEN.x - SIDE_WIDTH - 8.0
}

/// The values of the table row `name`, one for each file from left to right.
pub(super) fn row(frame: &Frame, name: &str) -> Vec<String> {
    let all = found(frame);
    let label = all
        .iter()
        .find(|(text, rect)| text == name && rect.left() >= side_left())
        .unwrap_or_else(|| panic!("no row {name}: {}", frame.text))
        .1;
    let mut values: Vec<(f32, String)> = all
        .iter()
        .filter(|(_, rect)| {
            (rect.center().y - label.center().y).abs() < 3.0 && rect.left() > label.right()
        })
        .map(|(text, rect)| (rect.left(), text.clone()))
        .collect();
    values.sort_by(|a, b| a.0.total_cmp(&b.0));
    values.into_iter().map(|(_, text)| text).collect()
}

fn table(frame: &Frame) -> Vec<Vec<String>> {
    ROWS.iter().map(|(name, _)| row(frame, name)).collect()
}

/// Files with one line for each pair of a second after the start of 2005-04-02 and a
/// solution quality, opened together; they stay after their folder is removed. Each line
/// lies north of the one before.
pub(super) fn files_at(made: &[(&str, &[(usize, u8)])]) -> Files {
    let tenths: Vec<(&str, Vec<(usize, u8)>)> = made
        .iter()
        .map(|&(name, epochs)| {
            (
                name,
                epochs
                    .iter()
                    .map(|&(s, quality)| (s * 10, quality))
                    .collect(),
            )
        })
        .collect();
    files_in_tenths(&tenths)
}

/// [`files_at`] with the times in tenths of a second.
pub(super) fn files_in_tenths(made: &[(&str, Vec<(usize, u8)>)]) -> Files {
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let count = MADE.fetch_add(1, Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("plots-{}-{count}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let paths = made
        .iter()
        .map(|(name, epochs)| {
            let mut text = String::from(
                "% (lat/lon/height=WGS84/ellipsoidal,Q=1:fix,2:float,3:sbas,4:dgps,5:single,\
                 6:ppp,ns=# of satellites)\n\
                 %  GPST          latitude(deg) longitude(deg)  height(m)   Q  ns\n",
            );
            for (i, &(tenth, quality)) in epochs.iter().enumerate() {
                let tenth = 5_184_000 + tenth;
                let second = format!("{}.{}", tenth / 10, tenth % 10);
                let latitude = 35.0 + i as f64 * 1e-6;
                writeln!(text, "1316 {second}00 {latitude:.9} 139.0 60.0 {quality} 9")
                    .expect("a line");
            }
            let path = folder.join(format!("{name}.pos"));
            std::fs::write(&path, text).expect("a file");
            path
        })
        .collect();
    let mut files = Files::default();
    files.add(paths);
    settle(&mut files, &egui::Context::default());
    std::fs::remove_dir_all(folder).expect("removed");
    files
}

/// [`files_at`] of one file.
pub(super) fn file_at(name: &str, epochs: &[(usize, u8)]) -> Files {
    files_at(&[(name, epochs)])
}

/// The filled pieces of the strips: rectangles left of the side column.
pub(super) fn strip_pieces(frame: &Frame) -> Vec<(egui::Rect, Color32)> {
    let mut all = Vec::new();
    frame.shapes.iter().for_each(|c| rects(&c.shape, &mut all));
    all.retain(|(rect, _)| {
        (rect.height() - 10.0).abs() < 0.1 && rect.width() > 20.0 && rect.right() <= side_left()
    });
    all
}

#[test]
fn a_hidden_file_is_in_no_plot_no_ground_plot_and_no_table() {
    let files = opened(&["rtk_gps_age", "rtk_gps_ar_cont"]);
    let mut list = LayerList::default();
    list.sync(&files, false);
    let both = list.plot_files(&files, true);
    let (number, color) = (both[1].file.number(), both[1].color);
    let painted = |frame: &Frame| {
        let mut colors = filled(frame);
        frame
            .shapes
            .iter()
            .for_each(|c| strokes(&c.shape, &mut colors));
        colors.contains(&color)
    };
    let (_, shown) = drawn(&both, true, SCREEN);
    // The end of the name, which a cut name keeps.
    assert!(painted(&shown) && shown.text.contains("t.pos"));
    drop(both);
    list.hide(TrackOrigin::File(number));
    let (view, last) = drawn(&list.plot_files(&files, true), true, SCREEN);
    assert!(!painted(&last), "a shape has the colour of the hidden file");
    assert!(!last.text.contains("t.pos"), "{}", last.text);
    assert_eq!(row(&last, "Epochs").len(), 1);
    assert_eq!(view.kept.as_ref().expect("lines").files.len(), 1);
    let marks = &view.scatter.as_ref().expect("marks").1.marks;
    assert!(!marks.is_empty() && marks.iter().all(|&(file, ..)| file == 0));
}

#[test]
fn right_after_the_reference_file_is_removed_the_texts_still_name_it() {
    let files = opened(&["pos_form_geoid", "rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let (mut view, last) = about(&ctx, Relative::ReferenceMean, &all, SCREEN);
    let sentence = "Relative to the mean of pos_form_geoid.pos.";
    let line = "pos_form_geoid.pos: heights above the geoid";
    assert!(last.text.contains(sentence), "{}", last.text);
    assert!(last.text.contains(line), "{}", last.text);
    // The work for the file that is left starts in this frame and is not done in it.
    let next = frame(&ctx, &mut view, &all[1..], true, SCREEN, Vec::new());
    assert!(view.position.computing());
    assert!(next.text.contains(sentence), "{}", next.text);
    assert!(next.text.contains(line), "{}", next.text);
}

#[test]
fn a_removed_reference_file_leaves_no_number_sentence_or_line() {
    let files = opened(&["pos_form_geoid", "rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let (mut view, before) = about(&ctx, Relative::ReferenceMean, &all, SCREEN);
    assert_ne!(row(&before, "Mean E")[1], "0.0000");
    let after = settled(&ctx, &mut view, &all[1..], true, SCREEN);
    assert!(!after.text.contains("pos_form_geoid"), "{}", after.text);
    let (_, fresh) = about(
        &egui::Context::default(),
        Relative::ReferenceMean,
        &all[1..],
        SCREEN,
    );
    assert_eq!(after.text, fresh.text);
}

#[test]
fn a_zoom_of_the_time_axis_leaves_the_table_of_the_whole_file() {
    let files = opened(&["rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let before = settled(&ctx, &mut view, &all, true, SCREEN);
    frame(
        &ctx,
        &mut view,
        &all,
        true,
        SCREEN,
        vec![egui::Event::PointerMoved(ON_A_PLOT)],
    );
    for _ in 0..4 {
        frame(&ctx, &mut view, &all, true, SCREEN, wheel(200.0));
    }
    let after = settled(&ctx, &mut view, &all, true, SCREEN);
    let zoomed = view.range.expect("a range of the user");
    let whole = whole_range(&all, view.origin.expect("an axis"));
    assert!(
        zoomed[1] - zoomed[0] < 0.8 * (whole[1] - whole[0]),
        "{zoomed:?} {whole:?}"
    );
    assert_eq!(row(&after, "Epochs"), ["115"]);
    assert_eq!(table(&after), table(&before));
}

/// The filled rectangles of a frame.
pub(super) fn rects(shape: &Shape, out: &mut Vec<(egui::Rect, Color32)>) {
    match shape {
        Shape::Rect(rect) => out.push((rect.rect, rect.fill)),
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| rects(shape, out)),
        _ => (),
    }
}

// 300 epochs of each type, one each second: the middle of each third has its type.
#[test]
fn each_painted_piece_of_a_strip_has_the_colour_of_its_type_in_the_key() {
    let epochs: Vec<(usize, u8)> = (0..900).map(|i| (i, [1, 2, 5][i / 300])).collect();
    let files = file_at("thirds", &epochs);
    let (_, last) = drawn(&plotted(&files), true, SCREEN);
    let mut all = Vec::new();
    last.shapes.iter().for_each(|c| rects(&c.shape, &mut all));
    let strip = strip_pieces(&last);
    let left = strip.iter().map(|(r, _)| r.left()).fold(f32::MAX, f32::min);
    let right = strip
        .iter()
        .map(|(r, _)| r.right())
        .fold(f32::MIN, f32::max);
    let names = found(&last);
    for (name, part) in [("fix", 1.0), ("float", 3.0), ("single", 5.0)] {
        let x = left + (right - left) * part / 6.0;
        let piece = strip
            .iter()
            .find(|(r, _)| r.left() <= x && x <= r.right())
            .unwrap_or_else(|| panic!("no piece for {name}"));
        let text = names
            .iter()
            .find(|(text, rect)| text == name && rect.left() >= side_left())
            .expect("the key")
            .1;
        // The square of the key stands just left of its name.
        let key = all
            .iter()
            .find(|(r, _)| {
                (r.width() - 10.0).abs() < 0.1
                    && (r.height() - 10.0).abs() < 0.1
                    && (r.center().y - text.center().y).abs() < 3.0
                    && (0.0..12.0).contains(&(text.left() - r.right()))
            })
            .expect("the square of the key");
        assert_eq!(piece.1, key.1, "{name}");
    }
}

#[test]
fn the_table_says_none_for_no_up_and_for_the_deviations_of_one_point() {
    let files = opened(&["pos_form_llh", "pos_form_geoid"]);
    let (_, last) = about(
        &egui::Context::default(),
        Relative::ReferenceMean,
        &plotted(&files),
        SCREEN,
    );
    for name in ["Mean U", "Std U", "RMS U"] {
        let values = row(&last, name);
        assert!(
            values[0] != "none" && values[1] == "none",
            "{name} {values:?}"
        );
    }
    assert_ne!(row(&last, "Std E")[1], "none");
    let files = file_at("one", &[(0, 1)]);
    let (_, last) = drawn(&plotted(&files), true, SCREEN);
    assert_eq!(row(&last, "Epochs"), ["1"]);
    assert_eq!(row(&last, "Mean E"), ["0.0000"]);
    for name in ["Std E", "Std N", "Std U"] {
        assert_eq!(row(&last, name), ["none"], "{name}");
    }
}
