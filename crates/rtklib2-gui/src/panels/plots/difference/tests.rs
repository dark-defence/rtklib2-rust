//! The difference of two files, each about its own mean. The expected numbers are
//! computed from the text of the stored files of `testdata/reference/` with a script of
//! own formulas.

use super::*;
use crate::job::Progress;
use crate::open::tests::opened;

/// Metres. Half of the last printed digit, and the steps of `f64` near 6.4e6 m.
const TOLERANCE_M: f64 = 1e-6;

/// The files, the number of pairs, then mean, standard deviation and root mean square of
/// east, north and up, and the horizontal distance of 95 % (m).
type Row = ([&'static str; 2], usize, [f64; 10]);

const ROWS: [Row; 4] = [
    (
        ["spp_multi_str1", "rtk_multi_ar_cont"],
        120,
        [
            0.0, 0.0, 0.0, 0.135947, 0.106488, 0.278247, 0.135380, 0.106043, 0.277085, 0.285195,
        ],
    ),
    (
        ["rtk_gps_kin", "rtk_gps_ar_cont"],
        115,
        [
            0.039883, -0.026899, -0.080828, 11.965176, 6.343835, 19.323406, 11.913106, 6.316250,
            19.239377, 1.470258,
        ],
    ),
    (
        ["pos_form_geoid", "pos_form_llh"],
        10,
        [
            0.0, 0.0, 0.0, 0.0, 0.0, 0.000048, 0.0, 0.0, 0.000046, 0.000001,
        ],
    ),
    (
        ["pos_form_enu_nobase", "pos_form_llh"],
        5,
        [
            0.005640, 0.037344, -0.070790, 0.050416, 0.048603, 0.097270, 0.045445, 0.057310,
            0.112162, 0.124406,
        ],
    ),
];

#[test]
fn the_numbers_about_the_mean_of_each_file() {
    for (names, pairs, expected) in ROWS {
        let files = opened(&names);
        let inputs: Vec<Input> = files
            .open_files()
            .map(|open| about_own_mean(open.series()))
            .collect();
        let got = difference(&inputs[0], &inputs[1], &Progress::default()).expect("pairs");
        assert_eq!(got.times.len(), pairs, "{names:?}");
        let summary = got.summary.expect("numbers");
        let std_dev = summary.std_dev.expect("two pairs");
        let numbers = [summary.mean, std_dev, summary.rms].concat();
        let numbers = numbers.into_iter().chain([summary.horizontal_95]);
        for (place, (number, expected)) in numbers.zip(expected).enumerate() {
            assert!(
                (number - expected).abs() < TOLERANCE_M,
                "{names:?}, number {place}: {number} and {expected}"
            );
        }
    }
}

#[test]
fn new_work_takes_the_text_of_a_failed_run_of_other_choices_away() {
    let files = opened(&["pos_form_llh", "pos_form_geoid"]);
    let plotted: Vec<PlotFile<'_>> = files
        .open_files()
        .map(|file| PlotFile {
            file,
            mark: crate::layers::Mark::Circle,
            color: egui::Color32::RED,
        })
        .collect();
    let numbers = [plotted[0].file.number(), plotted[1].file.number()];
    let mut tab = DifferenceTab {
        failed: Some((numbers, true)),
        ..DifferenceTab::default()
    };
    tab.update(&egui::Context::default(), &plotted, (numbers, false));
    assert!(tab.job.is_some() && tab.failed.is_none());
}

#[test]
fn a_return_to_a_held_result_takes_the_text_of_a_failed_run_away() {
    let files = opened(&["pos_form_llh", "pos_form_geoid"]);
    let plotted: Vec<PlotFile<'_>> = files
        .open_files()
        .map(|file| PlotFile {
            file,
            mark: crate::layers::Mark::Circle,
            color: egui::Color32::RED,
        })
        .collect();
    let numbers = [plotted[0].file.number(), plotted[1].file.number()];
    let (ctx, key) = (egui::Context::default(), (numbers, false));
    let mut tab = DifferenceTab::default();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while tab.outcome.is_none() {
        tab.update(&ctx, &plotted, key);
        assert!(std::time::Instant::now() < end, "the work goes on");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    tab.failed = Some((numbers, true));
    tab.update(&ctx, &plotted, key);
    assert!(tab.failed.is_none() && tab.job.is_none());
}
