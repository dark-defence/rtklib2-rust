//! `join_obs`: the files of one receiver as one list. The inputs are stored files, cut and
//! split in memory, so the expected value is the list of the whole file (rules of
//! `rtklib2_formats::rinex::join_obs`).

mod common;

use common::testdata;
use rtklib2_core::obs::{CodeSelection, ObsEpoch};
use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;
use rtklib2_formats::rinex::{RinexObs, join_obs, read_obs_file};

const SYSTEMS: [System; 7] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
    System::Navic,
    System::Sbas,
];

fn stored(name: &str) -> RinexObs {
    read_obs_file(testdata(name)).unwrap()
}

#[test]
fn a_thinner_file_of_the_same_station_adds_nothing() {
    let whole = stored("rinex/30400920.05o");
    let thin = stored("rinex/30400920_60s.05o");
    let joined = join_obs(vec![whole.clone(), thin]);
    assert_eq!(joined.epochs, whole.epochs);
    assert!(!joined.epochs.is_empty());
}

/// The two halves of a list: the epochs up to `cut` and the rest, each with its marks.
fn halves(whole: &RinexObs, cut: usize) -> [RinexObs; 2] {
    let mut first = whole.clone();
    first.epochs.truncate(cut);
    first.marks.retain(|mark| mark.epoch <= cut);
    let mut second = whole.clone();
    second.epochs.drain(..cut);
    second.marks.retain(|mark| mark.epoch > cut);
    for mark in &mut second.marks {
        mark.epoch -= cut;
    }
    [first, second]
}

#[test]
fn two_halves_give_the_whole_file_in_either_order() {
    let whole = stored("reference/ubx_20080526_tm2_304.obs");
    // A mark stands behind the last epoch of the first half.
    let [first, second] = halves(&whole, 12);
    assert_eq!(first.marks.last().map(|mark| mark.epoch), Some(12));
    let joined = join_obs(vec![first.clone(), second.clone()]);
    assert_eq!(joined.epochs, whole.epochs);
    assert_eq!(joined.marks, whole.marks);
    assert_eq!(join_obs(vec![second, first]).epochs, whole.epochs);
}

#[test]
fn one_file_is_sorted_and_its_marks_follow() {
    let whole = stored("reference/ubx_20080526_tm2_304.obs");
    let mut exchanged = whole.clone();
    exchanged.epochs.swap(2, 3);
    // The first mark stands before the epoch at 3, which is now at 2.
    exchanged.marks[0].epoch = 2;
    let joined = join_obs(vec![exchanged]);
    assert_eq!(joined.epochs, whole.epochs);
    assert_eq!(joined.marks, whole.marks);
}

/// The file with the satellites of one side of `gps` and a selection for these systems.
fn split(whole: &RinexObs, gps: bool) -> RinexObs {
    let mut part = whole.clone();
    for epoch in &mut part.epochs {
        epoch
            .satellites
            .retain(|sat| (sat.satellite.system() == System::Gps) == gps);
        let header = epoch.code_selection.unwrap();
        let mut selection = CodeSelection::default();
        for system in SYSTEMS {
            if (system == System::Gps) == gps {
                let codes: Vec<Code> = (0..CodeSelection::FREQUENCY_INDEXES)
                    .filter_map(|index| header.code(system, index))
                    .collect();
                selection.select(system, &codes);
            }
        }
        epoch.code_selection = Some(selection);
    }
    part
}

#[test]
fn two_files_that_split_the_systems_give_each_its_choice() {
    let whole = stored("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx");
    let joined = join_obs(vec![split(&whole, true), split(&whole, false)]);
    assert_eq!(joined.epochs.len(), whole.epochs.len());
    for (got, want) in joined.epochs.iter().zip(&whole.epochs) {
        assert_eq!((got.time, &got.satellites), (want.time, &want.satellites));
        let codes = |epoch: &ObsEpoch, system| -> Vec<Option<Code>> {
            let selection = epoch.code_selection.unwrap();
            (0..CodeSelection::FREQUENCY_INDEXES)
                .map(|index| selection.code(system, index))
                .collect()
        };
        for sat in &want.satellites {
            let system = sat.satellite.system();
            assert_eq!(codes(got, system), codes(want, system), "{system:?}");
        }
    }
}

#[test]
fn satellites_with_another_choice_of_their_system_are_left_out() {
    let whole = stored("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx");
    let mut first = whole.clone();
    let mut second = whole.clone();
    let dropped = first.epochs[0].satellites.remove(0).satellite;
    let system = dropped.system();
    let selection = |epoch: &ObsEpoch| epoch.code_selection.unwrap();
    let joined = join_obs(vec![first.clone(), second.clone()]);
    assert_eq!(joined.epochs, whole.epochs);
    // Another choice of the system of the satellite that only the second file has.
    let mut other = selection(&second.epochs[0]);
    other.select(system, &[]);
    second.epochs[0].code_selection = Some(other);
    let joined = join_obs(vec![first.clone(), second.clone()]);
    assert!(
        joined.epochs[0]
            .satellites
            .iter()
            .all(|s| s.satellite != dropped)
    );
    // An epoch without a selection is not mixed with one that has it.
    second.epochs[0].code_selection = None;
    let joined = join_obs(vec![first, second]);
    assert_eq!(
        joined.epochs[0].satellites.len(),
        whole.epochs[0].satellites.len() - 1
    );
}

#[test]
fn the_station_is_that_of_the_last_file_and_the_counts_add_up() {
    let mut first = stored("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx");
    let second = stored("rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx");
    first.skipped_records = 2;
    first.unread_values = 3;
    let joined = join_obs(vec![first.clone(), second.clone()]);
    assert_eq!(joined.station, second.station);
    assert_eq!(joined.version, first.version);
    assert_eq!(joined.skipped_records, 2 + second.skipped_records);
    assert_eq!(joined.unread_values, 3 + second.unread_values);
    // The first file wins for a satellite that both give.
    assert_eq!(joined.epochs.len(), first.epochs.len());
    for (both, one) in joined.epochs.iter().zip(&first.epochs) {
        for sat in &one.satellites {
            assert!(both.satellites.contains(sat));
        }
    }
}
