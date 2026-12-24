//! Tests of the difference of the stored output of RTKLIB-EX in `testdata/reference/`.
//! The expected numbers are computed from the text of the stored files with 50-digit
//! arithmetic.

use std::sync::Arc;

use super::*;
use crate::open::tests::opened;
use crate::solution_file::LocalPoint;
use crate::track::SolutionKind;

/// Metres. Half of the last printed digit, and the steps of `f64` near 6.4e6 m.
const TOLERANCE_M: f64 = 1e-6;

/// The difference of the stored files `first` and `second`.
fn of(first: &str, second: &str) -> Option<Differences> {
    let files = opened(&[first, second]);
    let all: Vec<Input> = files
        .open_files()
        .map(|open| Input::of(open.file()))
        .collect();
    difference(&all[0], &all[1], &Progress::default())
}

fn near(got: [f64; 3], expected: [f64; 3]) -> bool {
    got.iter()
        .zip(expected)
        .all(|(g, e)| (g - e).abs() < TOLERANCE_M)
}

fn pair(got: &Differences, place: usize) -> [f64; 3] {
    std::array::from_fn(|axis| got.values[axis][place])
}

/// Files, pairs, mean, standard deviation, RMS and the 95 % distance.
type Row = (&'static str, &'static str, usize, [[f64; 3]; 3], f64);

const ROWS: [Row; 7] = [
    (
        "spp_multi_str1",
        "rtk_multi_ar_cont",
        120,
        [
            [0.779812, -0.520579, -1.796491],
            [0.135947, 0.106488, 0.278247],
            [0.791476, 0.531269, 1.817734],
        ],
        1.109908,
    ),
    (
        "rtk_gps_age",
        "rtk_gps_ar_cont",
        115,
        [
            [-0.046373, -0.037283, -0.223461],
            [0.155887, 0.537810, 1.417799],
            [0.161987, 0.536763, 1.429199],
        ],
        0.604984,
    ),
    // Only this row sees whether the axes stand at the second file.
    (
        "rtk_gps_kin",
        "rtk_gps_ar_cont",
        115,
        [
            [0.934803, -0.592197, -1.854429],
            [11.965174, 6.343832, 19.323408],
            [11.949658, 6.343891, 19.328376],
        ],
        0.576623,
    ),
    (
        "rtk_gps_mask",
        "rtk_gps_ar_cont",
        92,
        [
            [-0.074723, 0.219896, 0.550189],
            [0.036025, 0.155471, 0.347980],
            [0.082869, 0.268818, 0.649986],
        ],
        0.430746,
    ),
    (
        "rtk_gps_ar_gap",
        "rtk_gps_ar_cont",
        11,
        [
            [0.002344, 0.022239, -0.007364],
            [0.007774, 0.073760, 0.024422],
            [0.007774, 0.073760, 0.024422],
        ],
        0.245988,
    ),
    (
        "pos_form_enu",
        "pos_form_llh",
        10,
        [
            [-0.000022, -0.000056, 0.000037],
            [0.000043, 0.000049, 0.000048],
            [0.000046, 0.000073, 0.000059],
        ],
        0.000143,
    ),
    (
        "pos_form_xyz",
        "pos_form_llh",
        10,
        [
            [0.000006, 0.000005, 0.000010],
            [0.000030, 0.000034, 0.000053],
            [0.000029, 0.000033, 0.000051],
        ],
        0.000089,
    ),
];

#[test]
fn e1_the_numbers_of_each_pair_of_files_and_e4() {
    for (first, second, pairs, [mean, std, rms], h95) in ROWS {
        let got = of(first, second).expect("a common place");
        assert_eq!(got.times.len(), pairs, "{first}");
        let summary = got.summary.expect("pairs");
        assert!(near(summary.mean, mean), "{first}: {:?}", summary.mean);
        let got_std = summary.std_dev.expect("two pairs");
        assert!(near(got_std, std), "{first}: {got_std:?}");
        assert!(near(summary.rms, rms), "{first}: {:?}", summary.rms);
        let got_h95 = summary.horizontal_95;
        assert!((got_h95 - h95).abs() < TOLERANCE_M, "{first}: {got_h95}");
    }
}

#[test]
fn e1_the_first_and_the_last_pair() {
    let got = of("spp_multi_str1", "rtk_multi_ar_cont").expect("a common place");
    assert!(near(pair(&got, 0), [0.200994, -0.518739, -1.708500]));
    assert!(near(pair(&got, 119), [0.733857, -0.638466, -1.457200]));
    assert_eq!(got.fewer, 120);
    assert!(got.largest_apart_s < 1e-6 && !got.vectors && got.no_up.is_none());
    assert!(got.gaps.is_empty(), "{:?}", got.gaps);
}

#[test]
fn e2_swapped_files_give_the_same_pairs_and_the_other_sign() {
    let one = of("spp_multi_str1", "rtk_multi_ar_cont").expect("a common place");
    let other = of("rtk_multi_ar_cont", "spp_multi_str1").expect("a common place");
    assert_eq!(one.times, other.times);
    let (mean, back) = (
        one.summary.expect("pairs").mean,
        other.summary.expect("pairs").mean,
    );
    assert!(near(mean, back.map(|v| -v)), "{mean:?} {back:?}");
}

#[test]
fn e5_files_of_two_days_have_no_moment_in_common() {
    let got = of("spp_multi_str1", "rtk_gps_age").expect("a common place");
    assert!(got.times.is_empty() && got.summary.is_none());
    let [[first, last], [other, _]] = got.spans;
    assert!(last - first > 0.0 && other - first != 0.0);
}

// The geoid file differs from the other one in its heights only, by about 36 m.
#[test]
fn e6_a_height_above_the_geoid_gives_no_up_against_another_height() {
    let got = of("pos_form_geoid", "pos_form_llh").expect("a common place");
    assert_eq!((got.times.len(), got.no_up), (10, Some(NoUp::File)));
    let summary = got.summary.expect("pairs");
    assert!(summary.mean[0].abs() < TOLERANCE_M && summary.mean[1].abs() < TOLERANCE_M);
    assert!(summary.horizontal_95 < TOLERANCE_M);
    assert!(summary.mean[2].is_nan() && got.values[2].iter().all(|v| v.is_nan()));
    let other = of("pos_form_llh", "pos_form_geoid").expect("a common place");
    assert_eq!(other.no_up, Some(NoUp::Reference));
}

#[test]
fn e6_vectors_from_a_base_station_have_a_difference_among_themselves_only() {
    let got = of("pos_form_enu_nobase", "pos_form_enu_nobase").expect("vectors");
    assert!(got.vectors && got.times.len() == 5);
    assert!(got.values.iter().flatten().all(|&v| v == 0.0));
    assert!(of("pos_form_enu_nobase", "pos_form_llh").is_none());
    assert!(of("pos_form_llh", "pos_form_enu_nobase").is_none());
}

#[test]
fn vectors_from_a_base_station_are_first_minus_second() {
    let input = |vectors: &[[f64; 3]]| {
        let points = vectors.iter().enumerate().map(|(i, &vector)| LocalPoint {
            time: Time::from_gps_week(1316, 518_400.0 + i as f64).expect("a time"),
            vector,
            kind: SolutionKind::Fix,
        });
        Input {
            source: Source::FromBase(Arc::new(points.collect())),
            base: None,
        }
    };
    let first = input(&[[10.0, 20.0, 3.0], [11.0, 21.0, 4.0]]);
    let second = input(&[[7.0, 25.0, 1.0], [7.5, 24.0, 1.5]]);
    let got = difference(&first, &second, &Progress::default()).expect("a difference");
    assert!(got.vectors);
    assert!(near(pair(&got, 0), [3.0, -5.0, 2.0]));
    assert!(near(pair(&got, 1), [3.5, -3.0, 2.5]));
}
