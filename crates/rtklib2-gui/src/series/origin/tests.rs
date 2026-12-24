//! Tests of the origins on the stored output of RTKLIB-EX in `testdata/reference/`, and
//! of the straight line on made-up points. The expected numbers of the stored files are
//! computed from the text of each stored file with 50-digit arithmetic.

use super::*;
use crate::compare::{Summary, summary};
use crate::open::tests::opened;
use crate::solution_file::{Places, SolutionFile};
use crate::track::SolutionKind;

/// Metres. Half of the last printed digit, and the steps of `f64` near 6.4e6 m.
const TOLERANCE_M: f64 = 1e-6;

fn input(file: &SolutionFile) -> Input {
    Input {
        source: match &file.places {
            Places::Earth { points, heights } => Source::Earth {
                points: Arc::clone(points),
                heights: *heights,
            },
            Places::FromBase(points) => Source::FromBase(Arc::new(points.clone())),
        },
        base: file.base,
    }
}

/// The stored files of `names` as inputs.
fn inputs<const N: usize>(names: [&str; N]) -> [Input; N] {
    let files = opened(&names);
    let all: Vec<Input> = files.open_files().map(|open| input(open.file())).collect();
    all.try_into().unwrap_or_else(|_| panic!("{N} files"))
}

fn typed() -> Origin {
    Origin::Typed(Some(TypedPlace {
        latitude_deg: -35.315_525_8,
        longitude_deg: 149.010_055_5,
        height_m: 799.84,
    }))
}

fn about_file(origin: Origin, file: &Input, reference: &Input, same: bool) -> About {
    about(origin, file, reference, same, &Progress::default())
}

fn numbers(about: About) -> (Summary, Option<NoUp>) {
    let About::Offsets { values, no_up } = about else {
        panic!("no offsets");
    };
    let points: Vec<[f64; 3]> = (0..values[0].len())
        .map(|i| [values[0][i], values[1][i], values[2][i]])
        .collect();
    (summary(&points).expect("points"), no_up)
}

/// Mean, standard deviation, RMS (east, north, up) and the 95 % distance; `None` for a
/// value that is not listed.
struct Expected {
    mean: [f64; 3],
    std: Option<[f64; 3]>,
    rms: Option<[f64; 3]>,
    h95: f64,
}

fn row(mean: [f64; 3], std: [f64; 3], rms: [f64; 3], h95: f64) -> Expected {
    Expected {
        mean,
        std: Some(std),
        rms: Some(rms),
        h95,
    }
}

fn check(name: &str, got: &Summary, expected: &Expected) {
    let near = |got: f64, expected: f64| (got - expected).abs() < TOLERANCE_M;
    let all = |got: [f64; 3], expected: [f64; 3]| (0..3).all(|i| near(got[i], expected[i]));
    assert!(all(got.mean, expected.mean), "{name}: mean {:?}", got.mean);
    if let Some(std) = expected.std {
        let got = got.std_dev.expect("two points");
        assert!(all(got, std), "{name}: std {got:?}");
    }
    if let Some(rms) = expected.rms {
        assert!(all(got.rms, rms), "{name}: rms {:?}", got.rms);
    }
    let h95 = got.horizontal_95;
    assert!(near(h95, expected.h95), "{name}: h95 {h95}");
}

const ZERO: [f64; 3] = [0.0; 3];
const SPP_STD: [f64; 3] = [0.117850, 0.106603, 0.278673];
const AR_STD: [f64; 3] = [0.047843, 0.003073, 0.012457];

// The straight line of one file and each row of the table of one file: `spp_multi_str1`.
#[test]
fn n1_a_single_point_file_about_each_origin() {
    use Origin::{EachMean, FirstPoint, LastPoint, Line, ReferenceMean};
    let [file] = inputs(["spp_multi_str1"]);
    let own = [0.117358, 0.106158, 0.277510];
    for (origin, expected) in [
        (EachMean, row(ZERO, SPP_STD, own, 0.272199)),
        (ReferenceMean, row(ZERO, SPP_STD, own, 0.272199)),
        (
            FirstPoint,
            row(
                [0.129539, 0.025848, -0.220730],
                SPP_STD,
                [0.174795, 0.109259, 0.354589],
                0.332151,
            ),
        ),
        (
            LastPoint,
            row(
                [0.051870, 0.118944, -0.340630],
                SPP_STD,
                [0.128309, 0.159428, 0.439364],
                0.321597,
            ),
        ),
        (
            Line,
            row(
                ZERO,
                [0.110571, 0.101686, 0.278575],
                [0.110109, 0.101262, 0.277412],
                0.247283,
            ),
        ),
        (
            typed(),
            Expected {
                mean: [0.781725, -0.526734, -1.790230],
                std: None,
                rms: Some([0.790485, 0.537325, 1.811611]),
                h95: 1.109965,
            },
        ),
    ] {
        let (got, no_up) = numbers(about_file(origin, &file, &file, true));
        check("spp_multi_str1", &got, &expected);
        assert_eq!(no_up, None);
    }
}

#[test]
fn n1_an_rtk_file_about_each_origin() {
    use Origin::{BaseStation, EachMean, FirstPoint, Line};
    let [file] = inputs(["rtk_multi_ar_cont"]);
    for (origin, expected) in [
        (
            EachMean,
            row(ZERO, AR_STD, [0.047643, 0.003060, 0.012405], 0.006787),
        ),
        (
            FirstPoint,
            row(
                [-0.449278, 0.027687, -0.132739],
                AR_STD,
                [0.451797, 0.027856, 0.133318],
                0.456660,
            ),
        ),
        (
            Line,
            row(
                ZERO,
                [0.046716, 0.002973, 0.012457],
                [0.046521, 0.002960, 0.012405],
                0.021559,
            ),
        ),
        (
            BaseStation,
            row(
                [-9.286671, 69.645747, -2.604127],
                AR_STD,
                [9.286793, 69.645747, 2.604157],
                70.265264,
            ),
        ),
        (
            typed(),
            Expected {
                mean: [0.001914, -0.006156, 0.006261],
                std: None,
                rms: Some([0.047682, 0.006874, 0.013895]),
                h95: 0.008478,
            },
        ),
    ] {
        let (got, no_up) = numbers(about_file(origin, &file, &file, true));
        check("rtk_multi_ar_cont", &got, &expected);
        assert_eq!(no_up, None);
    }
}

#[test]
fn n1_the_other_files_of_the_table() {
    use Origin::{BaseStation, EachMean};
    for (name, origin, expected) in [
        (
            "rtk_gps_age",
            EachMean,
            row(
                ZERO,
                [0.157901, 0.540696, 1.428456],
                [0.157213, 0.538340, 1.422232],
                0.562777,
            ),
        ),
        (
            "rtk_gps_ar_cont",
            EachMean,
            row(
                ZERO,
                [0.032779, 0.012854, 0.068396],
                [0.032636, 0.012798, 0.068098],
                0.014025,
            ),
        ),
        (
            "rtk_gps_ar_cont",
            BaseStation,
            row(
                [-953.341353, 3196.236895, -6.394679],
                [0.032787, 0.012837, 0.068396],
                [953.341353, 3196.236895, 6.395042],
                3335.389390,
            ),
        ),
        (
            "pos_form_geoid",
            EachMean,
            row(
                ZERO,
                [0.078125, 0.071534, 0.252311],
                [0.074116, 0.067863, 0.239363],
                0.245847,
            ),
        ),
        (
            "pos_form_llh",
            EachMean,
            Expected {
                mean: ZERO,
                std: Some([0.078125, 0.071534, 0.252308]),
                rms: None,
                h95: 0.245848,
            },
        ),
        (
            "pos_form_enu_nobase",
            EachMean,
            row(
                ZERO,
                [0.123751, 0.033279, 0.330479],
                [0.110686, 0.029766, 0.295589],
                0.223662,
            ),
        ),
        (
            "pos_form_enu_nobase",
            BaseStation,
            row(
                [-953.405540, 3196.226840, -6.274440],
                [0.123751, 0.033279, 0.330479],
                [953.405546, 3196.226840, 6.281399],
                3335.419116,
            ),
        ),
    ] {
        let [file] = inputs([name]);
        let (got, _) = numbers(about_file(origin, &file, &file, true));
        check(name, &got, &expected);
    }
}

// 118 of 120 and 111 of 115 epochs are fixed.
#[test]
fn n1_the_share_of_fix() {
    let files = opened(&["rtk_multi_ar_cont", "rtk_gps_ar_cont"]);
    for (open, share) in files.open_files().zip(["98.3", "96.5"]) {
        let Places::Earth { points, .. } = &open.file().places else {
            panic!("no place");
        };
        let fix = points.count(SolutionKind::Fix) as f64;
        assert_eq!(format!("{:.1}", 100.0 * fix / points.len() as f64), share);
    }
}

#[test]
fn n2_two_files_about_one_origin() {
    let [age, cont] = inputs(["rtk_gps_age", "rtk_gps_ar_cont"]);
    let std = [0.157901, 0.540696, 1.428456];
    for (origin, expected) in [
        (
            Origin::ReferenceMean,
            row(
                [-0.046373, -0.037283, -0.223461],
                std,
                [0.163910, 0.539630, 1.439680],
                0.607938,
            ),
        ),
        (
            Origin::FirstPoint,
            row(
                [0.234264, 0.031285, -0.928709],
                std,
                [0.282127, 0.539248, 1.698600],
                0.640408,
            ),
        ),
        (
            Origin::LastPoint,
            row(
                [-0.043531, -0.065237, -0.299409],
                std,
                [0.163129, 0.542278, 1.453406],
                0.634685,
            ),
        ),
        (
            Origin::Line,
            row(
                [-0.046373, -0.037283, -0.223461],
                [0.155836, 0.540622, 1.426957],
                [0.161939, 0.539556, 1.438206],
                0.605820,
            ),
        ),
        (
            Origin::BaseStation,
            row(
                [-953.387696, 3196.199505, -6.618128],
                [0.158022, 0.541394, 1.428179],
                [953.387709, 3196.199550, 6.769164],
                3335.500173,
            ),
        ),
    ] {
        let (got, _) = numbers(about_file(origin, &age, &cont, false));
        check("rtk_gps_age", &got, &expected);
    }
    let [spp, multi] = inputs(["spp_multi_str1", "rtk_multi_ar_cont"]);
    let (got, _) = numbers(about_file(Origin::ReferenceMean, &spp, &multi, false));
    let expected = Expected {
        mean: [0.779812, -0.520579, -1.796491],
        std: None,
        rms: Some([0.788593, 0.531292, 1.817798]),
        h95: 1.105127,
    };
    check("spp_multi_str1", &got, &expected);
}

// East and north of the file above the geoid about the mean of the other one.
#[test]
fn n4_a_height_above_the_geoid_has_no_up_against_another_height() {
    let [geoid, llh] = inputs(["pos_form_geoid", "pos_form_llh"]);
    for (file, reference, lost) in [(&geoid, &llh, NoUp::File), (&llh, &geoid, NoUp::Reference)] {
        let About::Offsets { values, no_up } =
            about_file(Origin::ReferenceMean, file, reference, false)
        else {
            panic!("no offsets");
        };
        assert_eq!(no_up, Some(lost));
        assert!(values[2].iter().all(|up| up.is_nan()));
    }
    let (got, _) = numbers(about_file(Origin::ReferenceMean, &geoid, &llh, false));
    let std = got.std_dev.expect("ten points");
    for (got, expected) in [
        (got.mean[0], 0.0),
        (got.mean[1], 0.0),
        (std[0], 0.078125),
        (std[1], 0.071534),
        (got.rms[0], 0.074116),
        (got.rms[1], 0.067863),
        (got.horizontal_95, 0.245847),
    ] {
        assert!((got - expected).abs() < TOLERANCE_M, "{got} {expected}");
    }
    assert!(got.mean[2].is_nan() && got.rms[2].is_nan() && std[2].is_nan());
    // About the base station and about a typed place: no Up either.
    for origin in [Origin::BaseStation, typed()] {
        let (_, no_up) = numbers(about_file(origin, &geoid, &geoid, true));
        assert_eq!(no_up, Some(NoUp::File));
    }
    // About its own end: Up.
    let (_, no_up) = numbers(about_file(Origin::FirstPoint, &geoid, &geoid, true));
    assert_eq!(no_up, None);
}

#[test]
fn n5_a_file_with_no_named_base_station() {
    let [local, llh] = inputs(["pos_form_enu_nobase", "pos_form_llh"]);
    let own = [
        Origin::EachMean,
        Origin::ReferenceMean,
        Origin::FirstPoint,
        Origin::LastPoint,
        Origin::Line,
        Origin::BaseStation,
    ];
    for origin in own {
        let (_, no_up) = numbers(about_file(origin, &local, &local, true));
        assert_eq!(no_up, None);
    }
    let missing = |about| match about {
        About::Nothing(missing) => missing,
        About::Offsets { .. } => panic!("offsets"),
    };
    let neither = Missing::Unplaced {
        file: true,
        reference: false,
    };
    assert_eq!(missing(about_file(typed(), &local, &local, true)), neither);
    for origin in own.into_iter().skip(1) {
        // The other file has nothing when this one is the reference file.
        let got = missing(about_file(origin, &llh, &local, false));
        let reference = Missing::Unplaced {
            file: false,
            reference: true,
        };
        assert_eq!(got, reference);
        // And this one has nothing about another reference file.
        assert_eq!(missing(about_file(origin, &local, &llh, false)), neither);
    }
    // A reference file that names no base station in its header.
    let [spp] = inputs(["spp_multi_str1"]);
    let got = missing(about_file(Origin::BaseStation, &llh, &spp, false));
    assert_eq!(got, Missing::NoBaseStation);
    let got = missing(about_file(Origin::Typed(None), &llh, &llh, true));
    assert_eq!(got, Missing::Untyped);
}

#[test]
fn n6_one_point_and_two_points() {
    let one = summary(&[[1.0, 2.0, 3.0]]).expect("a point");
    assert_eq!(one.std_dev, None);
    // Two points 2 m apart: the divisor n - 1 = 1 gives the square root of 2.
    let two = summary(&[[0.0; 3], [2.0, 0.0, 0.0]]).expect("points");
    assert!((two.std_dev.expect("two")[0] - 2.0_f64.sqrt()).abs() < 1e-12);
}

#[test]
fn n7_the_line_of_points_on_a_line_keeps_them() {
    let start = Time::from_gps_week(2_000, 100.0).expect("a time");
    let base = [-4_052_000.0, 4_212_000.0, -2_545_000.0];
    let speed = [12.0, -16.0, 0.0];
    let points: Vec<(Time, [f64; 3])> = (0..864_000)
        .map(|i| {
            let dt = i as f64 * 0.1;
            let place = std::array::from_fn(|axis| base[axis] + speed[axis] * dt);
            (start + dt, place)
        })
        .collect();
    let line = Line::fit(|| points.iter().copied()).expect("a line");
    let farthest = points
        .iter()
        .map(|(time, place)| {
            let at = line.at(*time);
            (0..3)
                .map(|i| (place[i] - at[i]).powi(2))
                .sum::<f64>()
                .sqrt()
        })
        .fold(0.0, f64::max);
    assert!(farthest < TOLERANCE_M, "{farthest}");
    // Two points at one time give no slope.
    let same = [(start, base), (start, [base[0] + 2.0, base[1], base[2]])];
    let line = Line::fit(|| same.iter().copied()).expect("a line");
    assert_eq!(line.at(start + 10.0), [base[0] + 1.0, base[1], base[2]]);
}
