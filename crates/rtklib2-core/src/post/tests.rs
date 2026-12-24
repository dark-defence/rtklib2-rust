//! Tests of the pairs and of the passes with hand-made epochs. The expected base epochs and
//! orders follow the rules of the module documentation of `post`. The values are chosen by
//! hand, so that a wrong tie, a wrong direction or a wrong tolerance gives another epoch.

use alloc::vec::Vec;

use super::pairs::Pairing;
use crate::obs::ObsEpoch;
use crate::time::Time;

fn at(seconds: f64) -> Time {
    Time::from_gps_week(2300, seconds).expect("a time")
}

fn epochs(seconds: &[f64]) -> Vec<ObsEpoch> {
    seconds
        .iter()
        .map(|&s| ObsEpoch {
            time: at(s),
            satellites: Vec::new(),
            code_selection: None,
        })
        .collect()
}

/// The time of week (s) of the base epoch of each rover time, in the order of `rover`.
fn pairs(base: &[f64], rover: &[f64], interpolate: bool, backward: bool) -> Vec<Option<f64>> {
    let base = epochs(base);
    let mut pairing = Pairing::new(&base, interpolate, backward);
    rover
        .iter()
        .map(|&s| {
            pairing
                .next_base(at(s))
                .map(|epoch| epoch.time.to_gps_week().1)
        })
        .collect()
}

const BASE: [f64; 3] = [0.0, 30.0, 60.0];

#[test]
fn closest_epoch_with_ties_in_both_directions() {
    let forward = pairs(&BASE, &[14.0, 15.0, 44.0, 45.0, 100.0], false, false);
    assert_eq!(
        forward,
        [0.0, 30.0, 30.0, 60.0, 60.0].map(Some),
        "a tie takes the later epoch"
    );
    let backward = pairs(&BASE, &[46.0, 45.0, 16.0, 15.0, -9.0], false, true);
    assert_eq!(
        backward,
        [60.0, 30.0, 30.0, 0.0, 0.0].map(Some),
        "a tie takes the earlier epoch"
    );
}

#[test]
fn the_search_does_not_go_back() {
    assert_eq!(pairs(&BASE, &[60.0, 0.0], false, false), [Some(60.0); 2]);
    assert_eq!(pairs(&BASE, &[0.0, 60.0], false, true), [Some(0.0); 2]);
}

#[test]
fn interpolation_takes_the_first_epoch_after_the_rover() {
    let forward = pairs(&BASE, &[10.0, 30.02, 30.03, 60.0, 61.0, 0.0], true, false);
    assert_eq!(
        forward,
        [Some(30.0), Some(30.0), Some(60.0), Some(60.0), None, None]
    );
    let backward = pairs(&BASE, &[50.0, 29.98, 29.97, 0.0, -1.0, 60.0], true, true);
    assert_eq!(
        backward,
        [Some(30.0), Some(30.0), Some(0.0), Some(0.0), None, None]
    );
}

#[test]
fn short_base_lists() {
    for interpolate in [false, true] {
        for backward in [false, true] {
            assert_eq!(pairs(&[], &[1.0, 2.0], interpolate, backward), [None, None]);
        }
    }
    assert_eq!(pairs(&[30.0], &[0.0, 90.0], false, false), [Some(30.0); 2]);
    assert_eq!(pairs(&[30.0], &[90.0, 0.0], false, true), [Some(30.0); 2]);
    assert_eq!(
        pairs(&[30.0], &[0.0, 90.0], true, false),
        [Some(30.0), None]
    );
    assert_eq!(pairs(&[30.0], &[90.0, 0.0], true, true), [Some(30.0), None]);
    // A base that ends before the rover: the last epoch, or none with interpolation.
    assert_eq!(pairs(&BASE, &[90.0], false, false), [Some(60.0)]);
    assert_eq!(pairs(&BASE, &[90.0], true, false), [None]);
}
