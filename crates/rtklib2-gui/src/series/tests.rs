//! Tests of the series of a solution file and of its thinning. The expected numbers of the
//! stored files of RTKLIB-EX in `testdata/reference/` are computed from the text of each
//! stored file with 50-digit arithmetic.

use std::path::PathBuf;

use super::*;
use crate::job::Progress;
use crate::solution_file::{Limits, SolutionFile, open, read};

fn file(name: &str) -> SolutionFile {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference");
    let path = folder.join(format!("{name}.pos"));
    open(&path, Limits::of_program(0), &Progress::default()).expect("a solution file")
}

fn series(text: &str) -> Series {
    let all = Limits::of_program(0);
    let file = read("x".to_owned(), text.as_bytes(), all, &Progress::default());
    Series::of(&file.expect("a solution file").places).expect("points")
}

// Standard deviations with the divisor n - 1, and the horizontal distance from the mean
// with the rank `ceil(0.95 n)`, all in m.
#[test]
fn the_series_of_a_file_has_the_spread_of_its_points() {
    for (name, std, h95) in [
        ("spp_multi_str1", [0.117850, 0.106603, 0.278673], 0.272199),
        (
            "rtk_multi_ar_cont",
            [0.047843, 0.003073, 0.012457],
            0.006787,
        ),
        ("rtk_gps_age", [0.157901, 0.540696, 1.428456], 0.562777),
        ("rtk_gps_ar_cont", [0.032779, 0.012854, 0.068396], 0.014025),
        ("pos_form_geoid", [0.078125, 0.071534, 0.252311], 0.245847),
        ("pos_form_llh", [0.078125, 0.071534, 0.252308], 0.245848),
        (
            "pos_form_enu_nobase",
            [0.123751, 0.033279, 0.330479],
            0.223662,
        ),
    ] {
        let file = file(name);
        let series = Series::of(&file.places).expect("points");
        let points: Vec<[f64; 3]> = (0..series.times.len())
            .map(|i| [series.east[i], series.north[i], series.up[i]])
            .collect();
        let statistics = compare::statistics(&points).expect("points");
        let n = statistics.n as f64;
        for (got, expected) in statistics.std_dev.iter().zip(std) {
            let got = got * (n / (n - 1.0)).sqrt();
            assert!((got - expected).abs() < 1e-6, "{name}: {got} {expected}");
        }
        assert!(statistics.mean.iter().all(|m| m.abs() < 1e-6), "{name}");
        let mut distances: Vec<f64> = points.iter().map(|p| p[0].hypot(p[1])).collect();
        distances.sort_by(f64::total_cmp);
        let rank = (95 * distances.len()).div_ceil(100);
        let got = distances[rank - 1];
        assert!((got - h95).abs() < 1e-6, "{name}: {got} {h95}");
        if let Some(spread) = file.spread_m {
            assert!((spread - h95).abs() < 1e-6, "{name}: {spread} {h95}");
        }
    }
}

// Week 100 starts on a Sunday, and 90,000 s are one day and 3,600 s. On the equator at
// longitude 0 north is z, east is y and up is x. The mean of the two points lies 5 m north
// of the equator, so up is not 0 but some micrometres.
#[test]
fn times_count_from_the_midnight_before_the_first_point() {
    let made = series(
        "%  GPST x-ecef(m) y-ecef(m) z-ecef(m) Q\n\
         100 90000 6400000 0 0 1\n100 90001 6400000 2 10 1\n",
    );
    assert_eq!(made.midnight.to_gps_week(), (100, 86_400.0));
    assert_eq!(made.times, [3_600.0, 3_601.0]);
    for (got, expected) in [
        (&made.east, [-1.0, 1.0]),
        (&made.north, [-5.0, 5.0]),
        (&made.up, [0.0, 0.0]),
    ] {
        for (got, expected) in got.iter().zip(expected) {
            assert!((got - expected).abs() < 1e-5, "{made:?}");
        }
    }
    let from_base = series(
        "%  GPST e-baseline(m) n-baseline(m) u-baseline(m) Q\n\
         100 1 1 2 3 1\n100 2 3 6 9 1\n",
    );
    assert_eq!(from_base.east, [-1.0, 1.0]);
    assert_eq!(from_base.north, [-2.0, 2.0]);
    assert_eq!(from_base.up, [-3.0, 3.0]);
}

// Steps of 1 s, then one of 10 s: longer than 5.5 times the step before.
#[test]
fn a_long_step_in_time_is_a_gap_of_the_series() {
    let header = "%  GPST latitude(deg) longitude(deg) height(m) Q\n";
    let lines: String = [0, 1, 2, 12, 13]
        .iter()
        .map(|second| format!("100 {second} 35 139 70 1\n"))
        .collect();
    assert_eq!(series(&format!("{header}{lines}")).gaps, [3]);
}

fn pairs(pieces: &[Vec<PlotPoint>]) -> Vec<Vec<(f64, f64)>> {
    let piece = |p: &Vec<PlotPoint>| p.iter().map(|p| (p.x, p.y)).collect();
    pieces.iter().map(piece).collect()
}

/// Ten points at the times 0 to 9 with their time as value.
fn ten() -> Vec<f64> {
    (0..10).map(f64::from).collect()
}

#[test]
fn a_column_keeps_its_first_smallest_largest_and_last_point() {
    let times = ten();
    let values = [5.0, 9.0, 5.5, 1.0, 6.0, 5.0, 5.0, 5.0, 5.0, 4.0];
    let got = columns(&times, &values, [0.0, 10.0], 2, &[]);
    assert_eq!(
        pairs(&got),
        [vec![
            (0.0, 5.0),
            (1.0, 9.0),
            (3.0, 1.0),
            (4.0, 6.0),
            (5.0, 5.0),
            (9.0, 4.0),
        ]]
    );
}

// A day of 10 points a second, one of them 100 m off.
#[test]
fn a_large_series_keeps_few_points_and_every_peak() {
    let times: Vec<f64> = (0..864_000).map(|i| f64::from(i) / 10.0).collect();
    let mut values: Vec<f64> = (0..864_000).map(|i| f64::from(i % 7) / 100.0).collect();
    values[432_123] = 100.0;
    let got = columns(&times, &values, [0.0, 86_400.0], 1_000, &[]);
    assert_eq!(got.len(), 1);
    let piece = &got[0];
    assert!(piece.len() <= 4_000, "{}", piece.len());
    // Columns of 86.4 s; a point on an edge of a column may count for either side.
    for column in 0..1_000 {
        let low = f64::from(column) * 86.4 + 0.05;
        let inside = piece.iter().filter(|p| p.x > low && p.x < low + 86.3);
        assert!((1..=4).contains(&inside.count()), "{column}");
    }
    assert!(piece.iter().any(|point| point.y == 100.0));
    assert_eq!(piece.first().map(|p| p.x), Some(0.0));
    assert_eq!(piece.last().map(|p| p.x), Some(times[863_999]));
}

#[test]
fn a_gap_and_a_missing_value_end_a_piece() {
    let times = ten();
    let mut values = ten();
    values[7] = f64::NAN;
    let got = columns(&times, &values, [0.0, 9.0], 100, &[3]);
    let x: Vec<Vec<f64>> = got
        .iter()
        .map(|piece| piece.iter().map(|p| p.x).collect())
        .collect();
    assert_eq!(
        x,
        [
            vec![0.0, 1.0, 2.0],
            vec![3.0, 4.0, 5.0, 6.0],
            vec![8.0, 9.0]
        ]
    );
    // A gap and a missing value at one point.
    assert_eq!(columns(&times, &values, [6.0, 9.0], 100, &[7]).len(), 2);
}

#[test]
fn a_range_keeps_one_point_on_each_side_of_it() {
    let times = ten();
    let x = |range| -> Vec<f64> {
        let got = columns(&times, &times, range, 100, &[]);
        got.iter().flatten().map(|p| p.x).collect()
    };
    assert_eq!(x([3.0, 5.0]), [2.0, 3.0, 4.0, 5.0, 6.0]);
    // Between two points: the line crosses the view.
    assert_eq!(x([4.25, 4.75]), [4.0, 5.0]);
    assert_eq!(x([4.0, 4.0]), [3.0, 4.0, 5.0]);
    assert_eq!(x([-5.0, -1.0]), [0.0; 0]);
    assert_eq!(x([10.0, 20.0]), [0.0; 0]);
    // The columns outside the range are their own: the points there stay.
    let got = columns(&times, &times, [1.0, 8.0], 1, &[]);
    let kept: Vec<f64> = got.iter().flatten().map(|p| p.x).collect();
    assert_eq!(kept, [0.0, 1.0, 8.0, 9.0]);
    assert_eq!(
        pairs(&columns(&[5.0], &[2.0], [0.0, 9.0], 100, &[])),
        [vec![(5.0, 2.0)]]
    );
    assert!(columns(&[5.0], &[2.0], [6.0, 9.0], 100, &[]).is_empty());
    assert!(columns(&[], &[], [0.0, 9.0], 100, &[]).is_empty());
}

// A gap before every second point: without a rule, each pair of points is a line of its
// own and nothing is thinned. 1,000 columns and one on each side keep 4 points each.
#[test]
fn gaps_inside_one_column_do_not_stop_the_thinning() {
    let times: Vec<f64> = (0..864_000).map(f64::from).collect();
    let values: Vec<f64> = (0..864_000).map(|i| f64::from(i % 7)).collect();
    let gaps: Vec<usize> = (1..432_000).map(|i| 2 * i).collect();
    for range in [[0.0, 864_000.0], [1_000.0, 800_000.0]] {
        let got = columns(&times, &values, range, 1_000, &gaps);
        let kept: usize = got.iter().map(Vec::len).sum();
        assert!(kept <= 4_008, "{kept}");
        assert!(kept > 2_000, "{kept}");
    }
}

// Columns of 10 s. A gap whose two neighbours lie in one column is not seen; one between
// two columns ends the line. A missing value is a gap of the same kind.
#[test]
fn a_gap_between_two_columns_ends_the_line() {
    let times = [1.0, 2.0, 8.0, 12.0, 14.0, 18.0, 25.0];
    let mut values = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
    let x = |values: &[f64], gaps: &[usize]| -> Vec<Vec<f64>> {
        columns(&times, values, [0.0, 30.0], 3, gaps)
            .iter()
            .map(|piece| piece.iter().map(|p| p.x).collect())
            .collect()
    };
    // Of the values that rise, a column keeps the first and the last one.
    assert_eq!(
        x(&values, &[2, 6]),
        [vec![1.0, 8.0, 12.0, 18.0], vec![25.0]]
    );
    assert_eq!(x(&values, &[3]), [vec![1.0, 8.0], vec![12.0, 18.0, 25.0]]);
    values[4] = f64::NAN;
    assert_eq!(x(&values, &[]), [vec![1.0, 8.0, 12.0, 18.0, 25.0]]);
    values[3] = f64::NAN;
    assert_eq!(x(&values, &[]), [vec![1.0, 8.0], vec![18.0, 25.0]]);
}

/// Times of 10 points a second.
fn tenths(count: usize) -> Vec<f64> {
    (0..count).map(|i| i as f64 / 10.0).collect()
}

#[test]
fn t1_one_single_epoch_among_fixed_ones_stays_in_the_strip() {
    let times = tenths(864_000);
    let mut kinds = vec![SolutionKind::Fix; times.len()];
    kinds[432_123] = SolutionKind::Single;
    let columns = strip(&times, &kinds, [0.0, times[times.len() - 1]], 1_000, &[]);
    let of = |kind| columns.iter().filter(|&&c| c == Some(kind)).count();
    assert_eq!(of(SolutionKind::Single), 1);
    assert_eq!(of(SolutionKind::Fix), 999);
}

#[test]
fn t2_a_gap_of_one_hour_leaves_columns_empty() {
    // One point a second for an hour, an hour with nothing, one more hour.
    let times: Vec<f64> = (0..3_600).chain(7_200..10_800).map(f64::from).collect();
    let kinds = vec![SolutionKind::Fix; times.len()];
    let columns = strip(&times, &kinds, [0.0, 10_800.0], 300, &[3_600]);
    let empty: Vec<usize> = (0..300).filter(|&i| columns[i].is_none()).collect();
    assert_eq!(empty, (100..200).collect::<Vec<usize>>());
    // Sparse points without a gap leave no empty column between them.
    let columns = strip(&[0.0, 50.0, 100.0], &kinds[..3], [0.0, 100.0], 10, &[]);
    assert!(columns.iter().all(Option::is_some), "{columns:?}");
}

#[test]
fn the_points_of_a_kind_are_at_most_four_for_each_column() {
    let times = tenths(10_000);
    let values: Vec<f64> = (0..times.len()).map(|i| (i % 13) as f64).collect();
    let kinds: Vec<SolutionKind> = (0..times.len()).map(|i| SolutionKind::ALL[i % 5]).collect();
    let points = kind_points(&times, &values, &kinds, [0.0, 999.9], 10);
    for points in &points {
        assert!(points.len() > 10 && points.len() <= 40, "{}", points.len());
        assert!(points.windows(2).all(|p| p[0].x < p[1].x));
    }
    let none = kind_points(&times, &[f64::NAN; 10_000], &kinds, [0.0, 999.9], 10);
    assert!(none.iter().all(Vec::is_empty));
}
