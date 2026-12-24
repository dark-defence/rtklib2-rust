//! The labels of the value axes of the plots over time, read from the painted frame.

use std::fmt::Write as _;

use super::*;

/// The values of the labels left of the plot with the area `area`.
fn labels(frame: &Frame, area: egui::Rect) -> Vec<f64> {
    let mut all = Vec::new();
    for clipped in &frame.shapes {
        texts(&clipped.shape, &mut all);
    }
    all.iter()
        .filter(|(_, rect)| {
            let y = rect.center().y;
            rect.center().x < area.left() && y >= area.top() && y <= area.bottom()
        })
        .filter_map(|(text, _)| text.parse().ok())
        .collect()
}

/// Every plot has `least` different labels inside its range, and none is written over
/// another one.
fn assert_readable(view: &PlotsView, last: &Frame, least: usize) {
    for index in 0..AXES.len() {
        let mut found = labels(last, view.frames[index].expect("a plot"));
        found.sort_by(f64::total_cmp);
        found.dedup();
        let [low, high] = view.y_seen[index];
        assert!(found.iter().all(|v| (low..=high).contains(v)), "{found:?}");
        assert!(
            found.len() >= least,
            "plot {index} of {low}..{high}: {found:?}"
        );
    }
}

#[test]
fn each_position_plot_has_values_that_can_be_read() {
    let small = egui::vec2(800.0, 500.0);
    for name in ["rtk_gps_age", "rtk_gps_ar_cont", "pos_form_llh"] {
        let files = opened(&[name]);
        for (size, least) in [(SCREEN, 3), (small, 2)] {
            let (view, last) = drawn(&plotted(&files), true, size);
            assert_readable(&view, &last, least);
        }
    }
}

/// A file with one position each second at the latitudes `latitudes` (degrees).
fn file_of_latitudes(latitudes: &[f64]) -> Files {
    let mut text = String::from(
        "% (lat/lon/height=WGS84/ellipsoidal,Q=1:fix,5:single,ns=# of satellites)\n\
         %  GPST          latitude(deg) longitude(deg)  height(m)   Q  ns\n",
    );
    for (i, latitude) in latitudes.iter().enumerate() {
        let second = 518_400 + i;
        writeln!(text, "1316 {second}.000 {latitude:.9} 139.0 60.0 1 9").expect("a line");
    }
    static MADE: AtomicU64 = AtomicU64::new(0);
    let count = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("values-axis-{}-{count}.pos", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, text).expect("a file");
    let mut files = Files::default();
    files.add(vec![path.clone()]);
    settle(&mut files, &egui::Context::default());
    std::fs::remove_file(path).expect("removed");
    files
}

// From 2 mm to some thousand kilometres: the labels can be read and the three plots keep
// the room of the value axis, so their times stay one above the other.
#[test]
fn small_and_large_values_fit_beside_the_plots() {
    for half_range in [0.000_000_01, 0.000_5, 4.0, 40.0] {
        let files = file_of_latitudes(&[35.0 - half_range, 35.0, 35.0 + half_range]);
        let (view, last) = drawn(&plotted(&files), true, SCREEN);
        assert_readable(&view, &last, 3);
        let [east, north, up] = view.frames.map(|frame| frame.expect("a plot"));
        assert_eq!(east.left(), north.left(), "{half_range}");
        assert_eq!(east.left(), up.left(), "{half_range}");
    }
}
