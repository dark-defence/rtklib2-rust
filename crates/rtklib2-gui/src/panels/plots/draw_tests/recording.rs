//! The plots of the tracks of a recording: their points can be cut and their name can
//! change while the file stands for the same track. The points are made up.

use rtklib2_core::time::Time;

use super::super::Tab;
use super::super::position::Relative;
use super::difference::differ;
use super::*;
use crate::receivers::ReceiverId;
use crate::recording::{Plot, follow_plots};
use crate::track::{TrackOrigin, TrackPoint, TrackStore};

/// More points than three blocks of a track hold.
const POINTS: u32 = 600;

/// Two tracks of one recording, one point each second, each going east.
fn two_tracks() -> TrackStore {
    let mut store = TrackStore::default();
    let now = Instant::now();
    let id = ReceiverId::FIRST;
    for origin in [TrackOrigin::Raw(id), TrackOrigin::Processed(id)] {
        for second in 0..POINTS {
            let time = Time::from_gps_week(2399, f64::from(second)).expect("a time");
            let ecef = [6_378_137.0, f64::from(second), 0.0];
            let point = TrackPoint::new(Some(time), ecef, SolutionKind::Single);
            store.push(origin, point, now);
        }
    }
    store
}

fn follow(plots: &mut Vec<Plot>, store: &TrackStore, name: &str) {
    follow_plots(plots, store, ReceiverId::FIRST, name);
}

fn files(plots: &[Plot]) -> Vec<PlotFile<'_>> {
    plots
        .iter()
        .zip(COLORS)
        .map(|(plot, color)| PlotFile {
            file: &plot.file,
            mark: Mark::Circle,
            color,
        })
        .collect()
}

#[test]
fn a_cut_track_is_computed_again_and_stays_the_picked_reference() {
    let mut store = two_tracks();
    let mut plots = Vec::new();
    follow(&mut plots, &store, "log.ubx");
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    view.position.relative = Relative::FirstPoint;
    let second = plots[1].file.number();
    view.position.reference = Some(second);
    view.difference.picked = [Some(second), Some(plots[0].file.number())];
    settled(&ctx, &mut view, &files(&plots), true, SCREEN);
    let mut numbers = vec![second];
    for limit in [400, 100] {
        store.limit_to(limit);
        follow(&mut plots, &store, "log.ubx");
        let all = files(&plots);
        differ(&ctx, &mut view, &all, SCREEN);
        view.tab = Tab::Position;
        settled(&ctx, &mut view, &all, true, SCREEN);
        let now = all[1].file.number();
        assert!(!numbers.contains(&now), "{limit}");
        numbers.push(now);
        assert_eq!(view.position.reference_of(&all), now, "{limit}");
        let picked = view.difference.selected(&all);
        assert_eq!(picked, Some([now, all[0].file.number()]), "{limit}");
        for (file, track) in all.iter().zip(store.tracks()) {
            let number = file.file.number();
            let entry = view.position.entry(number).expect("an entry");
            assert_eq!(entry.numbers.epochs, track.points().count(), "{limit}");
            let series = file.file.series();
            let (values, _) = view.position.values(number, series).expect("values");
            assert_eq!(values[0].len(), series.times.len(), "{limit}");
            if number == now {
                let first = [values[0][0], values[1][0], values[2][0]];
                assert_eq!(first, [0.0; 3], "{limit}");
            }
        }
    }
}

#[test]
fn the_texts_take_a_new_name_of_the_recording() {
    let store = two_tracks();
    let mut plots = Vec::new();
    follow(&mut plots, &store, "log.ubx");
    let ctx = egui::Context::default();
    let mut view = PlotsView::default();
    view.position.relative = Relative::FirstPoint;
    let size = egui::vec2(2000.0, 800.0);
    settled(&ctx, &mut view, &files(&plots), true, size);
    differ(&ctx, &mut view, &files(&plots), size);
    follow(&mut plots, &store, "walk");
    let all = files(&plots);
    for tab in [Tab::Position, Tab::Difference] {
        view.tab = tab;
        let last = frame(&ctx, &mut view, &all, true, size, Vec::new());
        assert!(!last.text.contains("log.ubx"), "{}", last.text);
    }
    view.tab = Tab::Position;
    let last = frame(&ctx, &mut view, &all, true, size, Vec::new());
    let said = "Relative to the first point of walk, raw.";
    assert!(last.text.contains(said), "{}", last.text);
    view.tab = Tab::Difference;
    let last = frame(&ctx, &mut view, &all, true, size, Vec::new());
    let title = "East (m), walk, raw minus walk, processed";
    assert!(last.text.contains(title), "{}", last.text);
}
