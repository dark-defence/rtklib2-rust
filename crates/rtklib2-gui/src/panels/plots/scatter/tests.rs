//! Tests of the marks of the ground plot on made-up points, and of its texts.

use super::*;

/// 1,000,000 points of a file that fill a square of 20 m, and one far point.
fn many() -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<SolutionKind>) {
    let count = 1_000_000;
    let times: Vec<f64> = (0..count).map(|i| i as f64).collect();
    let mut east: Vec<f64> = (0..count)
        .map(|i| (i % 1_009) as f64 / 50.0 - 10.0)
        .collect();
    let north: Vec<f64> = (0..count).map(|i| (i % 997) as f64 / 50.0 - 10.0).collect();
    east[500] = 400.0;
    let kinds = vec![SolutionKind::Fix; count];
    (times, east, north, kinds)
}

#[test]
fn c1_four_million_points_give_few_marks_and_the_far_point_has_one() {
    let (times, east, north, kinds) = many();
    let clouds: Vec<Option<Cloud<'_>>> = (0..4)
        .map(|_| {
            Some(Cloud {
                times: &times,
                east: &east,
                north: &north,
                kinds: &kinds,
                shift: 0.0,
            })
        })
        .collect();
    let range = [0.0, 1e7];
    let near = marks(&clouds, range, half_of(14.0), 300.0, false);
    assert!(near.marks.len() <= 20_000, "{}", near.marks.len());
    assert!(near.marks.len() > 1_000, "{}", near.marks.len());
    assert_eq!(near.outside, 4);
    let all = marks(&clouds, range, half_of(400.0), 300.0, false);
    assert!(all.marks.len() <= 20_000);
    assert_eq!(all.outside, 0);
    // The far point lies alone at the right, in the last tenth of the square.
    assert!(all.marks.iter().any(|(_, _, at)| at.x > 270.0));
}

#[test]
fn only_points_of_the_times_on_screen_have_marks_and_each_kind_its_own() {
    let times = [0.0, 1.0, 2.0];
    let (east, north) = ([0.5, -0.5, 0.0], [0.5, -0.5, 0.0]);
    let kinds = [SolutionKind::Fix, SolutionKind::Single, SolutionKind::Fix];
    let cloud = |shift| {
        vec![Some(Cloud {
            times: &times,
            east: &east,
            north: &north,
            kinds: &kinds,
            shift,
        })]
    };
    let drawn = marks(&cloud(10.0), [10.0, 11.0], 1.0, 100.0, true);
    // East to the right, north up: the first point is at the upper right.
    let places: Vec<(SolutionKind, bool, bool)> = drawn
        .marks
        .iter()
        .map(|&(_, kind, at)| (kind, at.x > 50.0, at.y < 50.0))
        .collect();
    // Marks are painted in this order, so the fixed one is on top.
    assert_eq!(
        places,
        [
            (SolutionKind::Single, false, false),
            (SolutionKind::Fix, true, true)
        ]
    );
    assert_eq!(
        marks(&cloud(0.0), [10.0, 11.0], 1.0, 100.0, true)
            .marks
            .len(),
        0
    );
    let nothing = marks(&[None], [0.0, 1.0], 1.0, 100.0, false);
    assert!(nothing.marks.is_empty() && nothing.outside == 0);
}

#[test]
fn a_fixed_mark_lies_over_the_others_of_its_file_and_the_first_file_on_top() {
    use SolutionKind::{Corrected, Fix, Float, Other, Single};
    let kinds = [Fix, Float, Corrected, Single, Other];
    let times = [0.0, 1.0, 2.0, 3.0, 4.0];
    let place = [0.0; 5];
    let cloud = || {
        Some(Cloud {
            times: &times,
            east: &place,
            north: &place,
            kinds: &kinds,
            shift: 0.0,
        })
    };
    let drawn = marks(&[cloud(), cloud()], [0.0, 4.0], 1.0, 100.0, true);
    let order: Vec<(usize, SolutionKind)> = drawn
        .marks
        .iter()
        .map(|&(file, kind, _)| (file, kind))
        .collect();
    let painted = [Other, Single, Corrected, Float, Fix];
    let expected: Vec<(usize, SolutionKind)> = (0..2)
        .rev()
        .flat_map(|file| painted.map(|kind| (file, kind)))
        .collect();
    assert_eq!(order, expected);
}

#[test]
fn the_grid_step_and_its_text() {
    for (least, step, text) in [
        (0.003, 0.005, "5 mm"),
        (0.011, 0.02, "2 cm"),
        (0.05, 0.05, "5 cm"),
        (0.6, 1.0, "1 m"),
        (3.0, 5.0, "5 m"),
        (1_500.0, 2_000.0, "2 km"),
    ] {
        let got = nice_step(least);
        assert!((got - step).abs() < 1e-12, "{least}: {got}");
        assert_eq!(step_text(got), text, "{least}");
    }
    // Points that all lie at the origin still give a plot.
    assert_eq!(half_of(0.0), 0.01);
}
