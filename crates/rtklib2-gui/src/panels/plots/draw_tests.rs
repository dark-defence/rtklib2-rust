//! Tests that draw the view Plots without a window. A frame runs through
//! `egui::Context::run_ui`, as in the program. Positions are those of the stored output
//! of RTKLIB-EX in `testdata/reference/`, or made up.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui::epaint::{ClippedShape, ColorMode};
use eframe::egui::{Color32, Shape};

use super::position::Relative;
use super::*;
use crate::layers::LayerList;
use crate::open::tests::{made, opened, settle, stored};
use crate::open::{Files, Row};
use crate::series::origin::TypedPlace;

/// The size of the made-up window in points.
const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

/// What egui draws for a clash of two widget ids in a debug build.
const ID_CLASH_TEXTS: [&str; 3] = ["Double use of", "First use of", "Second use of"];

/// The colours of the test files, one for each place in the list.
const COLORS: [Color32; 7] = [
    Color32::from_rgb(10, 0, 0),
    Color32::from_rgb(20, 0, 0),
    Color32::from_rgb(30, 0, 0),
    Color32::from_rgb(40, 0, 0),
    Color32::from_rgb(50, 0, 0),
    Color32::from_rgb(60, 0, 0),
    Color32::from_rgb(70, 0, 0),
];

/// The open files of `files` with their looks.
fn plotted(files: &Files) -> Vec<PlotFile<'_>> {
    files
        .open_files()
        .zip(COLORS)
        .map(|(file, color)| PlotFile {
            file,
            mark: Mark::Circle,
            color,
        })
        .collect()
}

/// One frame of the view.
struct Frame {
    shapes: Vec<ClippedShape>,
    text: String,
    pressed: bool,
}

fn texts(shape: &Shape, out: &mut Vec<(String, egui::Rect)>) {
    match shape {
        Shape::Text(text) => out.push((
            text.galley.text().to_owned(),
            text.galley.rect.translate(text.pos.to_vec2()),
        )),
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
        _ => (),
    }
}

/// Draws one frame in a window of `size` with the events of the user.
fn frame(
    ctx: &egui::Context,
    view: &mut PlotsView,
    files: &[PlotFile<'_>],
    any_open: bool,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> Frame {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    let mut pressed = false;
    let mut output = ctx.run_ui(input, |ui| pressed = view.show(ui, files, any_open));
    output.textures_delta.clear();
    let mut all = Vec::new();
    for clipped in &output.shapes {
        texts(&clipped.shape, &mut all);
    }
    let _ = ctx.tessellate(output.shapes.clone(), output.pixels_per_point);
    Frame {
        shapes: output.shapes,
        text: all.into_iter().map(|(text, _)| text + "\n").collect(),
        pressed,
    }
}

/// Draws frames until the work of the view has ended, then two more; the last one is
/// given.
fn settled(
    ctx: &egui::Context,
    view: &mut PlotsView,
    files: &[PlotFile<'_>],
    any_open: bool,
    size: egui::Vec2,
) -> Frame {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        frame(ctx, view, files, any_open, size, Vec::new());
        if !view.position.computing() {
            break;
        }
        assert!(Instant::now() < end, "the work goes on");
        std::thread::sleep(Duration::from_millis(1));
    }
    frame(ctx, view, files, any_open, size, Vec::new());
    frame(ctx, view, files, any_open, size, Vec::new())
}

/// The frames of a new view in a new context until its work has ended; the last one is
/// given.
fn drawn(files: &[PlotFile<'_>], any_open: bool, size: egui::Vec2) -> (PlotsView, Frame) {
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let second = settled(&ctx, &mut view, files, any_open, size);
    for clash in ID_CLASH_TEXTS {
        assert!(!second.text.contains(clash), "{}", second.text);
    }
    (view, second)
}

/// The colour and the plot of each line that was drawn in one of [`COLORS`].
fn lines(shape: &Shape, clip: egui::Rect, out: &mut HashSet<(Color32, [i32; 2])>) {
    match shape {
        Shape::Path(path) if path.points.len() > 1 => {
            if let ColorMode::Solid(color) = path.stroke.color
                && COLORS.contains(&color)
            {
                out.insert((color, [clip.top() as i32, clip.bottom() as i32]));
            }
        }
        Shape::LineSegment { stroke, .. } if COLORS.contains(&stroke.color) => {
            out.insert((stroke.color, [clip.top() as i32, clip.bottom() as i32]));
        }
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| lines(shape, clip, out)),
        _ => (),
    }
}

fn line_count(frame: &Frame) -> usize {
    let mut out = HashSet::new();
    for clipped in &frame.shapes {
        lines(&clipped.shape, clipped.clip_rect, &mut out);
    }
    out.len()
}

#[test]
fn each_shown_file_has_a_line_in_each_of_the_three_plots() {
    for names in [
        &["rtk_gps_age"][..],
        &["rtk_gps_age", "rtk_gps_ar_cont"],
        &[
            "rtk_gps_age",
            "rtk_gps_ar_cont",
            "rtk_gps_kin",
            "spp_multi_str1",
            "rtk_multi_ar_cont",
            "pos_form_geoid",
            "pos_form_llh",
        ],
        &["pos_form_enu_nobase"],
        &["pos_form_geoid"],
    ] {
        let files = opened(names);
        let (view, frame) = drawn(&plotted(&files), true, SCREEN);
        assert_eq!(line_count(&frame), 3 * names.len(), "{names:?}");
        assert_eq!(view.kept.expect("lines").files.len(), names.len());
        assert!(frame.text.contains("Relative to the mean of each file."));
        for label in AXES {
            assert!(frame.text.contains(label), "{label}: {}", frame.text);
        }
        assert!(frame.text.contains("GPST"));
        assert!(!frame.text.contains(OPEN_TEXT));
    }
}

#[test]
fn a_hidden_file_has_no_line() {
    let files = opened(&["rtk_gps_age", "rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let (_, frame) = drawn(&all[1..], true, SCREEN);
    assert_eq!(line_count(&frame), 3);
    // Both hidden.
    let (view, frame) = drawn(&[], true, SCREEN);
    assert!(frame.text.contains("Show a file to see its plots."));
    assert!(!frame.text.contains(OPEN_TEXT));
    assert!(view.kept.is_none());
}

#[test]
fn with_no_open_file_the_view_has_a_button() {
    // Nothing added, and a file that is not read yet.
    let mut reading = Files::default();
    reading.add(vec![stored("rtk_gps_age")]);
    for files in [Files::default(), reading] {
        let (_, frame) = drawn(&plotted(&files), false, SCREEN);
        assert!(
            frame
                .text
                .contains("Open a solution file or a recording to see its plots.")
        );
        assert!(!frame.pressed);
    }
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let first = frame(&ctx, &mut view, &[], false, SCREEN, Vec::new());
    let mut all = Vec::new();
    first.shapes.iter().for_each(|c| texts(&c.shape, &mut all));
    let button = all.iter().find(|(text, _)| text == OPEN_TEXT);
    let pos = button.expect("the button").1.center();
    let click = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let events = vec![egui::Event::PointerMoved(pos), click(true), click(false)];
    assert!(frame(&ctx, &mut view, &[], false, SCREEN, events).pressed);
}

#[test]
fn each_plot_is_at_least_90_points_high() {
    let files = opened(&["rtk_gps_age"]);
    for size in [
        egui::vec2(540.0, 400.0),
        egui::vec2(1000.0, 700.0),
        egui::vec2(540.0, 150.0),
    ] {
        let (view, _) = drawn(&plotted(&files), true, size);
        assert!(
            view.heights.iter().all(|&h| h >= 90.0),
            "{size:?} {:?}",
            view.heights
        );
    }
    // A high window is filled: the head and the strip take less than a sixth of it.
    let (view, _) = drawn(&plotted(&files), true, egui::vec2(1000.0, 700.0));
    assert!(
        view.heights.iter().all(|&h| h > 190.0),
        "{:?}",
        view.heights
    );
}

/// The points of all kept lines.
fn line_points(view: &PlotsView) -> usize {
    view.kept
        .iter()
        .flat_map(|kept| &kept.files)
        .flatten()
        .flat_map(|drawing| &drawing.pieces)
        .map(Vec::len)
        .sum()
}

#[test]
fn large_files_give_few_points_and_the_second_frame_computes_nothing() {
    // Six files of 100,000 points reach the limit of all lines: without it each of the 18
    // lines would keep 4 points for each column of the window.
    for (count, points) in [(2, 864_000), (6, 100_000)] {
        let files = made(count, points);
        let (view, _) = drawn(&plotted(&files), true, SCREEN);
        assert!(line_points(&view) <= 60_000, "{}", line_points(&view));
        assert!(line_points(&view) > 10_000, "{}", line_points(&view));
        assert_eq!(view.computed, 1);
        // The bounds of the plot are those that were asked for.
        assert_eq!(view.range, None);
    }
}

/// The first and last time of the first plot of each file.
fn ends(view: &PlotsView) -> Vec<(f64, f64)> {
    let kept = view.kept.as_ref().expect("lines");
    kept.files
        .iter()
        .map(|drawings| {
            let points: Vec<&PlotPoint> = drawings[0].pieces.iter().flatten().collect();
            (points[0].x, points[points.len() - 1].x)
        })
        .collect()
}

/// Files with two made-up points each at `seconds` of week 100.
fn made_at(seconds: &[u32]) -> Files {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let folder = std::env::temp_dir().join(format!(
        "rtklib2-gui-plots-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&folder).expect("a folder");
    let paths = seconds.iter().map(|&second| {
        let path = folder.join(format!("{second}.pos"));
        let text = format!(
            "%  GPST x-ecef(m) y-ecef(m) z-ecef(m) Q\n\
             100 {second} 6400000 0 0 1\n100 {} 6400001 1 1 1\n",
            second + 5
        );
        std::fs::write(&path, text).expect("a file");
        path
    });
    let mut files = Files::default();
    files.add(paths.collect());
    settle(&mut files, &egui::Context::default());
    std::fs::remove_dir_all(folder).expect("removed");
    files
}

// The first midnight is that of week 100: 86,410 s is on the next day, 10 s on the first.
#[test]
fn files_of_two_days_share_one_time_axis() {
    let files = made_at(&[86_410, 10]);
    let (view, frame) = drawn(&plotted(&files), true, SCREEN);
    assert_eq!(ends(&view), [(86_410.0, 86_415.0), (10.0, 15.0)]);
    // Week 100 starts on 1981-12-06.
    assert!(
        frame.text.contains("GPST, day 1 = 1981-12-06"),
        "{}",
        frame.text
    );
}

/// One file of two runs of 4,000 points, a second apart, with 3,000 s between them.
fn made_with_a_gap() -> Files {
    let lines: String = (0..8_000)
        .map(|i| {
            let second = if i < 4_000 { i } else { i + 3_000 };
            format!("100 {second} {} {} {} 1\n", 6_400_000 + i % 7, i % 5, i % 3)
        })
        .collect();
    let folder = std::env::temp_dir().join(format!("rtklib2-gui-gap-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let path = folder.join("gap.pos");
    std::fs::write(
        &path,
        format!("%  GPST x-ecef(m) y-ecef(m) z-ecef(m) Q\n{lines}"),
    )
    .expect("a file");
    let mut files = Files::default();
    files.add(vec![path]);
    settle(&mut files, &egui::Context::default());
    std::fs::remove_dir_all(folder).expect("removed");
    files
}

/// The plot, and the left and right end on screen, of each line in the first colour.
fn line_ends(shape: &Shape, clip: egui::Rect, out: &mut Vec<(i32, f32, f32)>) {
    match shape {
        Shape::Path(path) if path.points.len() > 1 => {
            if matches!(path.stroke.color, ColorMode::Solid(color) if color == COLORS[0]) {
                let x = path.points.iter().map(|p| p.x);
                out.push((
                    clip.top() as i32,
                    x.clone().fold(f32::INFINITY, f32::min),
                    x.fold(f32::NEG_INFINITY, f32::max),
                ));
            }
        }
        // A line with many points in each pixel column is painted as a band.
        Shape::Band(band) if band.fill == COLORS[0] => {
            let x = band.points.iter().map(|p| p.x);
            out.push((
                clip.top() as i32,
                x.clone().fold(f32::INFINITY, f32::min),
                x.fold(f32::NEG_INFINITY, f32::max),
            ));
        }
        Shape::LineSegment { points, stroke } if stroke.color == COLORS[0] => {
            let [a, b] = [points[0].x, points[1].x];
            out.push((clip.top() as i32, a.min(b), a.max(b)));
        }
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| line_ends(shape, clip, out)),
        _ => (),
    }
}

// The gap is 3,000 of 11,000 s: no line may lie over that part of the width.
#[test]
fn no_line_crosses_a_long_step_in_time() {
    let files = made_with_a_gap();
    let (view, frame) = drawn(&plotted(&files), true, SCREEN);
    let mut lines = Vec::new();
    for clipped in &frame.shapes {
        line_ends(&clipped.shape, clipped.clip_rect, &mut lines);
    }
    lines.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let plots: Vec<_> = lines.chunk_by(|a, b| a.0 == b.0).collect();
    assert_eq!(plots.len(), AXES.len(), "{lines:?}");
    for plot in plots {
        let [(_, left, end), (_, start, right)] = plot else {
            panic!("{plot:?}");
        };
        assert!((start - end) / (right - left) > 0.25, "{plot:?}");
    }
    let kept = view.kept.as_ref().expect("lines");
    for drawing in &kept.files[0] {
        let [before, after] = &drawing.pieces[..] else {
            panic!("{} pieces", drawing.pieces.len());
        };
        // Thinned, and from the first to the last point of each run.
        for (piece, ends) in [(before, [0.0, 3_999.0]), (after, [7_000.0, 10_999.0])] {
            assert!(piece.len() < 4_000, "{}", piece.len());
            assert_eq!([piece[0].x, piece[piece.len() - 1].x], ends);
        }
    }
}

/// The middle of the plot of East in a window of [`SCREEN`].
const ON_A_PLOT: egui::Pos2 = egui::pos2(640.0, 150.0);

/// The numbers of the values left of the plot of East.
const ON_THE_VALUES: egui::Pos2 = egui::pos2(30.0, 150.0);

fn wheel(delta: f32) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(ON_A_PLOT),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, delta),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn the_wheel_zooms_time_and_a_double_click_shows_all() {
    let files = opened(&["rtk_gps_age"]);
    let shown = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let step = |view: &mut PlotsView, events| {
        frame(&ctx, view, &shown, true, SCREEN, events);
    };
    step(&mut view, Vec::new());
    step(&mut view, vec![egui::Event::PointerMoved(ON_A_PLOT)]);
    assert_eq!(view.range, None, "no event of the user, no own range");
    let all = view.kept.as_ref().expect("lines").key.range;
    step(&mut view, wheel(100.0));
    for _ in 0..30 {
        step(&mut view, Vec::new());
    }
    let zoomed = view.range.expect("a range of the user");
    assert!(
        zoomed[0] > all[0] && zoomed[1] < all[1],
        "{zoomed:?} {all:?}"
    );
    assert_eq!(view.kept.as_ref().expect("lines").key.range, zoomed);
    let click = |pressed| egui::Event::PointerButton {
        pos: ON_A_PLOT,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    step(&mut view, vec![click(true), click(false)]);
    step(&mut view, vec![click(true), click(false)]);
    assert_eq!(view.range, None);
    step(&mut view, Vec::new());
    assert_eq!(view.kept.as_ref().expect("lines").key.range, all);
}

// The range of the user stays on the same moments when an earlier file starts the axis.
#[test]
fn a_range_stays_on_its_moments_when_the_axis_starts_earlier() {
    let later = made_at(&[86_410]);
    let both = made_at(&[86_410, 10]);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    frame(&ctx, &mut view, &plotted(&later), true, SCREEN, Vec::new());
    view.range = Some([11.0, 13.0]);
    frame(&ctx, &mut view, &plotted(&later), true, SCREEN, Vec::new());
    assert_eq!(view.range, Some([11.0, 13.0]));
    frame(&ctx, &mut view, &plotted(&both), true, SCREEN, Vec::new());
    assert_eq!(view.range, Some([86_411.0, 86_413.0]));
    // All files closed: the next one starts with all its times.
    frame(&ctx, &mut view, &[], false, SCREEN, Vec::new());
    assert_eq!(view.range, None);
}

#[test]
fn the_values_of_the_plots_are_those_in_the_range_of_time() {
    let drawing = |points: &[(f64, f64)]| Drawing {
        pieces: vec![points.iter().map(|&(x, y)| PlotPoint::new(x, y)).collect()],
        marks: Vec::new(),
        kinds: Default::default(),
    };
    let one = drawing(&[(0.0, 100.0), (1.0, 2.0), (2.0, 4.0), (3.0, -100.0)]);
    let y = |range| y_range([&one].into_iter(), range);
    assert_eq!(y([1.0, 2.0]), Some([1.9, 4.1]));
    // A line that only crosses the view.
    assert_eq!(y([1.2, 1.8]), Some([-110.0, 110.0]));
    let flat = drawing(&[(0.0, 3.0), (1.0, 3.0)]);
    assert_eq!(y_range([&flat].into_iter(), [0.0, 1.0]), Some([2.0, 4.0]));
    assert_eq!(y_range([].into_iter(), [0.0, 1.0]), None);
}

#[test]
fn marks_stand_at_points_that_are_far_apart_or_alone() {
    let pieces = |lengths: &[usize]| -> Vec<Vec<PlotPoint>> {
        let mut x = 0.0;
        lengths
            .iter()
            .map(|&n| {
                (0..n)
                    .map(|_| {
                        x += 1.0;
                        PlotPoint::new(x, 0.0)
                    })
                    .collect()
            })
            .collect()
    };
    let range = [0.0, 100.0];
    // 4 points on 8 columns: two columns for each one.
    assert_eq!(marks(&pieces(&[4]), range, 8).len(), 4);
    assert_eq!(marks(&pieces(&[5]), range, 8).len(), 0);
    let alone = marks(&pieces(&[5, 1, 3]), range, 8);
    assert_eq!(alone.iter().map(|p| p.x).collect::<Vec<_>>(), [6.0]);
}

// A path stays with the program: its folder is in no text of the view or of the list.
#[test]
fn the_folder_of_a_file_is_in_no_text() {
    const FOLDER: &str = "hidden-folder-name";
    let folder = std::env::temp_dir().join(format!("{FOLDER}-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("inner")).expect("a folder");
    let good = folder.join("good.pos");
    std::fs::copy(stored("rtk_gps_age"), &good).expect("a copy");
    let bad = folder.join("bad.pos");
    std::fs::write(&bad, "nothing\n").expect("a file");
    let ctx = egui::Context::default();
    let mut files = Files::default();
    files.add(vec![
        good,
        bad,
        folder.join("gone.pos"),
        folder.join("inner"),
    ]);
    let row_texts = |files: &Files| -> String {
        files
            .rows()
            .map(|row| match row {
                Row::Waiting { name, .. } | Row::Reading { name, .. } => name.to_owned(),
                Row::Failed { name, text, .. } => format!("{name} {text}"),
                Row::Open(open) => format!("{} {} {:?}", open.name(), open.kinds(), open.file()),
                Row::Kml(open) => open.name().to_owned(),
            })
            .collect()
    };
    let mut all = row_texts(&files);
    files.poll(&ctx);
    all += &row_texts(&files);
    settle(&mut files, &ctx);
    all += &row_texts(&files);
    let (_, frame) = drawn(&plotted(&files), true, SCREEN);
    all += &frame.text;
    std::fs::remove_dir_all(folder).expect("removed");
    assert!(all.contains("good.pos") && all.contains("Not a solution file"));
    assert!(all.contains("Cannot read the file") && all.contains("Not a regular file."));
    assert!(!all.contains(FOLDER), "{all}");
}

/// A view that draws `files` about `relative` until its work has ended.
fn about(
    ctx: &egui::Context,
    relative: Relative,
    files: &[PlotFile<'_>],
    size: egui::Vec2,
) -> (PlotsView, Frame) {
    let mut view = PlotsView::default();
    settled(ctx, &mut view, files, true, size);
    view.position.relative = relative;
    let last = settled(ctx, &mut view, files, true, size);
    (view, last)
}

const EVERY_ORIGIN: [Relative; 7] = [
    Relative::EachMean,
    Relative::ReferenceMean,
    Relative::FirstPoint,
    Relative::LastPoint,
    Relative::Line,
    Relative::BaseStation,
    Relative::Known,
];

const FIVE: [&str; 5] = [
    "rtk_gps_ar_cont",
    "rtk_gps_age",
    "pos_form_geoid",
    "pos_form_enu_nobase",
    "pos_form_xyz",
];

#[test]
fn each_origin_draws_in_both_themes_and_both_windows() {
    let small = egui::vec2(800.0, 500.0);
    for count in [1, 2, 5] {
        let files = opened(&FIVE[..count]);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            for size in [SCREEN, small] {
                for relative in EVERY_ORIGIN {
                    let ctx = egui::Context::default();
                    ctx.set_theme(theme);
                    let (_, last) = about(&ctx, relative, &plotted(&files), size);
                    for clash in ID_CLASH_TEXTS {
                        assert!(!last.text.contains(clash), "{}", last.text);
                    }
                    for text in ["Position", "Relative to", "Colour", "East (m)"] {
                        assert!(last.text.contains(text), "{relative:?} {text}");
                    }
                    let needs =
                        count > 1 && !matches!(relative, Relative::EachMean | Relative::Known);
                    assert_eq!(last.text.contains("Reference file"), needs, "{relative:?}");
                    let known = relative == Relative::Known;
                    assert_eq!(last.text.contains("Known point..."), known);
                    let frames = "The program does not change reference frames.";
                    assert_eq!(last.text.contains(frames), known);
                }
            }
        }
    }
}

// The numbers of `rtk_gps_ar_cont` about its own mean, with 4 decimals.
#[test]
fn the_table_and_the_key_stand_beside_the_plots() {
    let files = opened(&["rtk_gps_ar_cont"]);
    let (_, last) = drawn(&plotted(&files), true, SCREEN);
    for text in [
        "Epochs",
        "115",
        "Share of fix",
        "96.5 %",
        "0.0328",
        "0.0129",
        "0.0684",
        "0.0326",
        "0.0140",
        "Horizontal 95%",
        "Whole file, not only the times on screen.",
        "Relative to the mean of each file.",
        "Ground, grid",
        "corrected (DGPS, SBAS, PPP)",
        "rtk_gps_ar_cont.pos",
    ] {
        assert!(last.text.contains(text), "{text}: {}", last.text);
    }
}

#[test]
fn without_a_known_point_the_view_offers_the_button_of_its_window() {
    let files = opened(&["rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let (mut view, last) = about(&ctx, Relative::Known, &all, SCREEN);
    assert!(
        last.text.contains("There is no known point."),
        "{}",
        last.text
    );
    assert!(!view.take_wants_point());
    let mut found = Vec::new();
    last.shapes.iter().for_each(|c| texts(&c.shape, &mut found));
    let button = found.iter().find(|(text, _)| text == "Known point...");
    let pos = button.expect("the button").1.center();
    let click = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let events = vec![egui::Event::PointerMoved(pos), click(true), click(false)];
    frame(&ctx, &mut view, &all, true, SCREEN, events);
    assert!(view.take_wants_point());
    assert!(!view.take_wants_point(), "once");
}

/// The colours of the filled shapes.
fn fills(shape: &Shape, out: &mut HashSet<Color32>) {
    match shape {
        Shape::Circle(circle) => {
            out.insert(circle.fill);
        }
        Shape::Rect(rect) => {
            out.insert(rect.fill);
        }
        Shape::Path(path) => {
            out.insert(path.fill);
        }
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| fills(shape, out)),
        _ => (),
    }
}

fn filled(frame: &Frame) -> HashSet<Color32> {
    let mut out = HashSet::new();
    for clipped in &frame.shapes {
        fills(&clipped.shape, &mut out);
    }
    out
}

#[test]
fn the_plots_and_the_table_take_the_looks_of_the_list() {
    let files = opened(&["rtk_gps_age", "rtk_gps_ar_cont"]);
    let mut list = LayerList::default();
    list.sync(&files, false);
    for dark in [true, false] {
        let ctx = egui::Context::default();
        ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        let all = list.plot_files(&files, dark);
        let mut view = PlotsView::default();
        let last = settled(&ctx, &mut view, &all, true, SCREEN);
        let mut stroked = HashSet::new();
        for clipped in &last.shapes {
            strokes(&clipped.shape, &mut stroked);
        }
        let filled = filled(&last);
        assert_eq!(
            (all.len(), all[0].mark, all[1].mark),
            (2, Mark::Circle, Mark::Diamond)
        );
        for plotted in &all {
            assert!(stroked.contains(&plotted.color), "a line, dark {dark}");
            assert!(filled.contains(&plotted.color), "a mark, dark {dark}");
            // The table cuts a long name in its middle; its end stays.
            let name = plotted.file.name();
            assert!(last.text.contains(&name[name.len() - 5..]), "{name}");
        }
    }
}

/// The colours of the lines.
fn strokes(shape: &Shape, out: &mut HashSet<Color32>) {
    match shape {
        Shape::Path(path) => {
            if let ColorMode::Solid(color) = path.stroke.color {
                out.insert(color);
            }
        }
        Shape::LineSegment { stroke, .. } => {
            out.insert(stroke.color);
        }
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| strokes(shape, out)),
        _ => (),
    }
}

// `rtk_gps_ar_cont` has fixed and float epochs, and no other.
#[test]
fn the_strips_and_the_points_by_type_have_the_colours_of_the_types() {
    let files = opened(&["rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    settled(&ctx, &mut view, &all, true, SCREEN);
    assert_eq!(view.strips.lines.len(), 1);
    let has = |kind| view.strips.lines[0].contains(&Some(kind));
    assert!(has(SolutionKind::Fix) && has(SolutionKind::Float));
    assert!(!has(SolutionKind::Single) && !has(SolutionKind::Other));
    view.position.shade = Shade::ByType;
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    let dark = ctx.theme() == egui::Theme::Dark;
    let filled = filled(&last);
    assert!(filled.contains(&kind_color(SolutionKind::Fix, dark)));
    assert!(filled.contains(&kind_color(SolutionKind::Float, dark)));
    // The line of a file is grey, and no shape has its colour but the table mark.
    assert_eq!(line_count(&last), 0);
    let kept = view.kept.as_ref().expect("lines");
    let points = &kept.files[0][0].kinds;
    assert!(
        !points[0].is_empty() && !points[1].is_empty(),
        "fix and float"
    );
    assert!(points[2..].iter().all(Vec::is_empty));
}

#[test]
fn colours_by_type_keep_the_limit_of_points() {
    let count = 864_000;
    let series = Series {
        midnight: Time::from_gps_week(100, 0.0).expect("a time"),
        times: (0..count).map(|i| i as f64 / 10.0).collect(),
        east: (0..count).map(|i| (i % 7) as f64).collect(),
        north: vec![0.0; count],
        up: vec![0.0; count],
        gaps: Vec::new(),
        kinds: (0..count).map(|i| SolutionKind::ALL[i % 5]).collect(),
    };
    let range = [0.0, series.times[count - 1]];
    let columns = column_count(10_000.0, 2, SolutionKind::ALL.len() + 1);
    let mut points = 0;
    for _ in 0..2 {
        for values in [&series.east, &series.north, &series.up] {
            let drawing = drawing(&series, values, (0.0, range, range), columns, true);
            points += drawing.pieces.iter().map(Vec::len).sum::<usize>();
            points += drawing.kinds.iter().map(Vec::len).sum::<usize>();
        }
    }
    assert!(points <= 60_000 && points > 20_000, "{points}");
}

#[test]
fn more_than_twelve_files_have_twelve_strips_and_a_line_of_text() {
    let files = made(14, 20);
    let (view, last) = drawn(&plotted_all(&files), true, SCREEN);
    assert_eq!(view.strips.lines.len(), 12);
    assert!(
        last.text.contains("2 more files have no strip."),
        "{}",
        last.text
    );
}

/// Every open file, each with the same look.
fn plotted_all(files: &Files) -> Vec<PlotFile<'_>> {
    files
        .open_files()
        .map(|file| PlotFile {
            file,
            mark: Mark::Square,
            color: COLORS[0],
        })
        .collect()
}

#[test]
fn a_double_click_on_the_ground_plot_shows_all_points() {
    // 235 points: the rank of 99.5 % is 234 of them (233.8 rounded up), so one point
    // is past the edge of the plot.
    let files = opened(&["rtk_gps_kin", "rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    assert!(last.text.contains("1 point outside\n"), "{}", last.text);
    let mut found = Vec::new();
    last.shapes.iter().for_each(|c| texts(&c.shape, &mut found));
    let title = found.iter().find(|(text, _)| text.starts_with("Ground"));
    let pos = title.expect("the title").1.left_top() + egui::vec2(100.0, 100.0);
    let click = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let events = vec![
        egui::Event::PointerMoved(pos),
        click(true),
        click(false),
        click(true),
        click(false),
    ];
    frame(&ctx, &mut view, &all, true, SCREEN, events);
    assert!(view.all_points.is_some());
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    assert!(!last.text.contains("outside"), "{}", last.text);
    // Another origin starts near the points again.
    view.position.relative = Relative::FirstPoint;
    settled(&ctx, &mut view, &all, true, SCREEN);
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    assert!(last.text.contains("outside"), "{}", last.text);
}

#[test]
fn the_list_says_why_the_base_station_is_off() {
    let files = opened(&["spp_multi_str1"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    let mut found = Vec::new();
    last.shapes.iter().for_each(|c| texts(&c.shape, &mut found));
    let list = found.iter().find(|(text, _)| text == "mean of each file");
    let pos = list.expect("the list").1.center();
    let click = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let events = vec![egui::Event::PointerMoved(pos), click(true), click(false)];
    frame(&ctx, &mut view, &all, true, SCREEN, events);
    let open = settled(&ctx, &mut view, &all, true, SCREEN);
    assert!(
        open.text.contains("The file names no base station."),
        "{}",
        open.text
    );
    assert!(open.text.contains("base station of reference file"));
}

#[test]
fn a_known_point_is_in_no_debug_text() {
    let files = opened(&["rtk_gps_ar_cont"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let (mut view, _) = about(&ctx, Relative::Known, &all, SCREEN);
    let place = TypedPlace {
        latitude_deg: 12.345_678_9,
        longitude_deg: 98.765_432_1,
        height_m: Some(4321.5),
    };
    view.set_known(Some(place));
    // The fields of the window show what the debug text leaves out.
    let held = crate::known_point::texts(&place).join(" ");
    let last = settled(&ctx, &mut view, &all, true, SCREEN);
    assert!(last.text.contains("Relative to the known point."));
    let debug = format!("{view:?}");
    assert!(debug.contains("Known"), "{debug}");
    for number in ["12.3456", "98.7654", "4321"] {
        assert!(held.contains(number), "{held}");
        assert!(!debug.contains(number), "{debug}");
    }
}

/// Drags from `from` by `by` and gives back the values that the plot of East showed in
/// the frame of the last move, next to those of the data.
fn drag(
    ctx: &egui::Context,
    view: &mut PlotsView,
    shown: &[PlotFile<'_>],
    from: egui::Pos2,
    by: egui::Vec2,
) -> ([f64; 2], [f64; 2]) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let step = |view: &mut PlotsView, events| {
        frame(ctx, view, shown, true, SCREEN, events);
    };
    step(view, vec![egui::Event::PointerMoved(from)]);
    step(view, vec![button(from, true)]);
    step(view, vec![egui::Event::PointerMoved(from + by / 2.0)]);
    step(view, vec![egui::Event::PointerMoved(from + by)]);
    let kept = view.kept.as_ref().expect("lines");
    let drawings = kept.files.iter().map(|drawings| &drawings[0]);
    let wanted = y_range(drawings, kept.key.range).expect("points");
    let seen = view.y_seen[0];
    step(view, vec![button(from + by, false)]);
    (seen, wanted)
}

fn assert_same_values(seen: [f64; 2], wanted: [f64; 2]) {
    let tolerance = 1e-9 * (wanted[1] - wanted[0]);
    for (seen, wanted) in seen.into_iter().zip(wanted) {
        assert!((seen - wanted).abs() <= tolerance, "{seen} {wanted}");
    }
}

// A drag on the plot and on the numbers of its values moves time only.
#[test]
fn a_drag_moves_time_and_leaves_the_values_to_the_data() {
    let files = opened(&["rtk_gps_age"]);
    let shown = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    frame(&ctx, &mut view, &shown, true, SCREEN, Vec::new());
    let all = view.kept.as_ref().expect("lines").key.range;
    let (seen, wanted) = drag(&ctx, &mut view, &shown, ON_A_PLOT, egui::vec2(80.0, 40.0));
    assert_same_values(seen, wanted);
    let moved = view.range.expect("a range of the user");
    assert!(moved[0] < all[0], "{moved:?} {all:?}");
    assert!(((moved[1] - moved[0]) - (all[1] - all[0])).abs() < 1e-6 * (all[1] - all[0]));

    let (seen, wanted) = drag(
        &ctx,
        &mut view,
        &shown,
        ON_THE_VALUES,
        egui::vec2(0.0, 40.0),
    );
    assert_same_values(seen, wanted);
}

// The right button would draw a box to zoom into, on the axis of values too.
#[test]
fn a_drag_with_the_right_button_changes_nothing() {
    let files = opened(&["rtk_gps_age"]);
    let shown = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    frame(&ctx, &mut view, &shown, true, SCREEN, Vec::new());
    frame(&ctx, &mut view, &shown, true, SCREEN, Vec::new());
    let kept = view.kept.as_ref().expect("lines");
    let drawings = kept.files.iter().map(|drawings| &drawings[0]);
    let wanted = y_range(drawings, kept.key.range).expect("points");
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let to = ON_A_PLOT + egui::vec2(150.0, 50.0);
    for events in [
        vec![egui::Event::PointerMoved(ON_A_PLOT)],
        vec![button(ON_A_PLOT, true)],
        // The box starts where the pointer is when egui takes the press for a drag.
        vec![egui::Event::PointerMoved(
            ON_A_PLOT + egui::vec2(20.0, 10.0),
        )],
        vec![egui::Event::PointerMoved(to)],
        vec![button(to, false)],
    ] {
        frame(&ctx, &mut view, &shown, true, SCREEN, events);
    }
    // The frame of the release.
    assert_same_values(view.y_seen[0], wanted);
    assert_eq!(view.range, None);
    frame(&ctx, &mut view, &shown, true, SCREEN, Vec::new());
    assert_same_values(view.y_seen[0], wanted);
    assert_eq!(view.range, None);
}

// A double click shows the whole time again, and its frame has the values of the data.
#[test]
fn a_double_click_keeps_the_values_of_the_data() {
    let files = opened(&["rtk_gps_age"]);
    let shown = plotted(&files);
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    frame(&ctx, &mut view, &shown, true, SCREEN, Vec::new());
    drag(&ctx, &mut view, &shown, ON_A_PLOT, egui::vec2(80.0, 0.0));
    frame(&ctx, &mut view, &shown, true, SCREEN, Vec::new());
    assert!(view.range.is_some());
    let kept = view.kept.as_ref().expect("lines");
    let drawings = kept.files.iter().map(|drawings| &drawings[0]);
    let wanted = y_range(drawings, kept.key.range).expect("points");
    let click = |pressed| egui::Event::PointerButton {
        pos: ON_A_PLOT,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let twice = vec![click(true), click(false), click(true), click(false)];
    frame(&ctx, &mut view, &shown, true, SCREEN, twice);
    assert_same_values(view.y_seen[0], wanted);
    assert_eq!(view.range, None);
}

// The first file of the list lies on top, as on the map: it is drawn last.
#[test]
fn the_first_file_is_drawn_over_the_others() {
    fn colours(shape: &Shape, out: &mut Vec<Color32>) {
        match shape {
            Shape::Path(path) => {
                if let ColorMode::Solid(color) = path.stroke.color {
                    out.push(color);
                }
            }
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| colours(shape, out)),
            _ => (),
        }
    }
    let files = opened(&["rtk_gps_age", "rtk_gps_ar_cont"]);
    let (_, drawn) = drawn(&plotted(&files), true, SCREEN);
    let mut order = Vec::new();
    for clipped in &drawn.shapes {
        colours(&clipped.shape, &mut order);
    }
    let last = |color| order.iter().rposition(|&c| c == color).expect("a line");
    assert!(last(COLORS[0]) > last(COLORS[1]));
}

mod cursor;
mod difference;
mod recording;
mod rows;
mod values_axis;
mod view;

/// The made-up point of the checks, `north` thousandths of a degree north of it.
fn near(north: f64) -> TypedPlace {
    TypedPlace {
        latitude_deg: -35.315_525_8 + north / 1000.0,
        longitude_deg: 149.010_055_5,
        height_m: Some(799.84),
    }
}

/// A view about the point [`near`] 0, computed.
fn about_near(ctx: &egui::Context, files: &[PlotFile<'_>]) -> (PlotsView, Frame) {
    let (mut view, _) = about(ctx, Relative::Known, files, SCREEN);
    view.set_known(Some(near(0.0)));
    let last = settled(ctx, &mut view, files, true, SCREEN);
    (view, last)
}

/// Half of the width of the ground plot (m).
fn half(view: &PlotsView) -> f64 {
    view.scatter.as_ref().expect("a ground plot").0.half
}

// The ground plot is of the result on screen: while the numbers about another point are
// computed there is none, not the marks about the old one.
#[test]
fn the_ground_plot_of_an_old_point_goes_with_its_numbers() {
    let files = opened(&["spp_multi_str1"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let (mut view, last) = about_near(&ctx, &all);
    assert!(last.text.contains("Ground, grid"), "{}", last.text);
    assert!(half(&view) < 10.0, "{}", half(&view));
    view.set_known(Some(near(1.0)));
    let first = frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    assert!(view.position.computing() && view.scatter.is_none());
    assert!(!first.text.contains("Ground, grid"), "{}", first.text);
    assert!(!first.text.contains("outside"), "{}", first.text);
    settled(&ctx, &mut view, &all, true, SCREEN);
    assert!(half(&view) > 100.0, "{}", half(&view));
    view.set_known(None);
    let gone = frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    assert!(!gone.text.contains("Ground, grid"), "{}", gone.text);
}

// Work that failed leaves no ground plot of the old point, and its text goes with the
// next point.
#[test]
fn failed_work_leaves_no_ground_plot_and_its_text_goes_with_the_next_point() {
    let files = opened(&["spp_multi_str1"]);
    let all = plotted(&files);
    let ctx = egui::Context::default();
    let (mut view, _) = about_near(&ctx, &all);
    let failed = "The numbers were not computed: an error in the program.";
    view.set_known(Some(near(1.0)));
    frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    view.position.fail_job();
    frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    let after = frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    assert!(!view.position.computing(), "no work is started again");
    assert!(!after.text.contains("Ground, grid"), "{}", after.text);
    assert!(after.text.contains(failed), "{}", after.text);
    view.set_known(Some(near(2.0)));
    let next = frame(&ctx, &mut view, &all, true, SCREEN, Vec::new());
    assert!(!next.text.contains(failed), "{}", next.text);
}
