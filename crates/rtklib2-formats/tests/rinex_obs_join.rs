//! `join_obs`: the files of one receiver as one list. The inputs are stored files, cut and
//! split in memory, so the expected value is the list of the whole file (rules of
//! `rtklib2_formats::rinex::join_obs`).

mod common;

use common::testdata;
use rtklib2_core::obs::{CodeSelection, ObsEpoch, SatObs, TimeMark};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use rtklib2_formats::rinex::{RinexObs, join_obs, read_obs_file};
use std::collections::BTreeMap;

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

/// The values that the engines take from one satellite, for the frequency indexes 0 to 3,
/// asked with the selection of its epoch.
fn values(sat: &SatObs, epoch: &ObsEpoch) -> String {
    let selection = epoch.code_selection.as_ref();
    let by_index: Vec<_> = (0..CodeSelection::FREQUENCY_INDEXES)
        .map(|index| {
            (
                sat.pseudorange(index, selection),
                sat.phase(index, selection),
                sat.doppler(index, selection),
                sat.snr(index, selection),
                sat.lli(index, selection),
                sat.pseudorange_std(index, selection),
                sat.phase_std(index, selection),
            )
        })
        .collect();
    format!("{by_index:?} {:?}", sat.transmission_pseudorange(selection))
}

fn epoch_at(file: &RinexObs, time: Time) -> Option<&ObsEpoch> {
    file.epochs
        .iter()
        .find(|epoch| (epoch.time - time).abs() <= 0.025)
}

/// Each satellite of each epoch of a file is in the joined list, with the values of its
/// file. The first file that gives a satellite counts. Gives the number of records by
/// system.
fn assert_own_values(joined: &RinexObs, parts: &[&RinexObs]) -> BTreeMap<System, usize> {
    let mut records = BTreeMap::new();
    for epoch in &joined.epochs {
        for sat in &epoch.satellites {
            let (own, record) = parts
                .iter()
                .filter_map(|part| epoch_at(part, epoch.time))
                .find_map(|own| {
                    let record = own.satellites.iter().find(|s| s.satellite == sat.satellite);
                    record.map(|record| (own, record))
                })
                .unwrap();
            assert_eq!(
                values(sat, epoch),
                values(record, own),
                "{:?}",
                sat.satellite
            );
            *records.entry(sat.satellite.system()).or_insert(0) += 1;
        }
    }
    for part in parts {
        for own in &part.epochs {
            let epoch = epoch_at(joined, own.time).unwrap();
            for record in &own.satellites {
                assert!(
                    epoch
                        .satellites
                        .iter()
                        .any(|s| s.satellite == record.satellite),
                    "{:?} is lost",
                    record.satellite
                );
            }
        }
    }
    records
}

/// Keeps the satellites that `keep` takes, and the epochs that still have one.
fn retain(mut file: RinexObs, keep: impl Fn(Satellite) -> bool) -> RinexObs {
    for epoch in &mut file.epochs {
        epoch.satellites.retain(|sat| keep(sat.satellite));
    }
    file.epochs.retain(|epoch| !epoch.satellites.is_empty());
    file
}

// One log as RINEX 2.11 (no selection) and as 3.04 (with a selection).
#[test]
fn two_versions_of_one_log_split_by_system_lose_no_satellite() {
    let gps = retain(stored("reference/testglo_211.obs"), |s| {
        s.system() == System::Gps
    });
    let others = retain(stored("reference/testglo_304.obs"), |s| {
        s.system() != System::Gps
    });
    for parts in [[&gps, &others], [&others, &gps]] {
        let joined = join_obs(parts.map(RinexObs::clone).to_vec());
        assert_eq!(joined.epochs.len(), 186);
        // Counted in the text of the two files.
        let records = assert_own_values(&joined, &parts);
        let want = [
            (System::Gps, 1674),
            (System::Glonass, 1100),
            (System::Sbas, 372),
        ];
        assert_eq!(records, BTreeMap::from(want));
    }
}

#[test]
fn another_choice_of_a_system_keeps_every_satellite() {
    let whole = stored("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx");
    let first = retain(whole.clone(), |s| {
        s.system() != System::Gps || s.prn() % 2 == 1
    });
    let mut second = whole.clone();
    for epoch in &mut second.epochs {
        let mut selection = epoch.code_selection.unwrap();
        selection.select(System::Gps, &[Code::L1C, Code::L2L]);
        epoch.code_selection = Some(selection);
    }
    let joined = join_obs(vec![first.clone(), second.clone()]);
    assert_eq!(joined.epochs.len(), whole.epochs.len());
    assert_own_values(&joined, &[&first, &second]);
}

// One satellite has no range on its chosen code of L1, but one on another code of L1: a
// join that drops the selection and keeps that signal would give it a range.
#[test]
fn an_epoch_with_no_selection_keeps_the_values_of_the_one_with_it() {
    let whole = stored("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx");
    let mut gps = retain(whole.clone(), |s| s.system() == System::Gps);
    let mut changed = 0;
    for epoch in &mut gps.epochs {
        let found = epoch.satellites.iter_mut().find(|sat| {
            [Code::L1C, Code::L1W].iter().all(|&code| {
                sat.signals
                    .iter()
                    .any(|s| s.code == code && s.pseudorange.is_some())
            })
        });
        if let Some(sat) = found {
            for signal in &mut sat.signals {
                if signal.code == Code::L1C {
                    signal.pseudorange = None;
                }
            }
            changed += 1;
        }
    }
    assert!(changed > 0);
    let mut others = retain(whole, |s| s.system() != System::Gps);
    for epoch in &mut others.epochs {
        epoch.code_selection = None;
    }
    for parts in [[&gps, &others], [&others, &gps]] {
        let joined = join_obs(parts.map(RinexObs::clone).to_vec());
        assert!(joined.epochs.iter().all(|e| e.code_selection.is_none()));
        assert_own_values(&joined, &parts);
    }
}

#[test]
fn a_file_that_adds_no_satellite_changes_no_epoch() {
    let whole = stored("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx");
    let mut second = retain(whole.clone(), |s| s.system() == System::Gps);
    for epoch in &mut second.epochs {
        epoch.code_selection = None;
    }
    assert_eq!(join_obs(vec![whole.clone(), second]).epochs, whole.epochs);
}

// The expected places are those of the line that RTKLIB-EX writes for the mark: between
// the last epoch of the first file and the first of the second one, or drawn back from the
// first two epochs when the second file is alone.
#[test]
fn a_late_mark_behind_the_first_epoch_of_a_later_file_goes_to_that_epoch() {
    let whole = stored("reference/ubx_20080526_tm2_304.obs");
    let [mut first, mut second] = halves(&whole, 10);
    first.marks.clear();
    // Half a second before the first epoch of the second file, behind it in the file.
    let time = Time::from_gps_week(1481, 107974.5).unwrap();
    second.marks = vec![TimeMark { time, epoch: 1 }];
    let place = |parts: Vec<RinexObs>| join_obs(parts).marks[0].epoch;
    let empty = retain(first.clone(), |_| false);
    assert_eq!(place(vec![first.clone(), second.clone()]), 10);
    assert_eq!(place(vec![second.clone()]), 1);
    assert_eq!(place(vec![empty, second.clone()]), 1);
    // Also when the second file has that one epoch only.
    second.epochs.truncate(1);
    assert_eq!(place(vec![first.clone(), second.clone()]), 10);
    // A mark that is not late stays behind the epoch.
    second.marks[0].time = Time::from_gps_week(1481, 107975.5).unwrap();
    assert_eq!(place(vec![first, second]), 11);
}

// The places are counted by hand: the number of joined epochs before the mark.
#[test]
fn marks_keep_their_places_without_an_epoch_after_them() {
    let whole = stored("reference/ubx_20080526_tm2_304.obs");
    let mut file = whole.clone();
    file.epochs.truncate(10);
    let last = whole.epochs.len();
    let time = |epoch: usize| whole.epochs[epoch].time;
    let mark = |time: Time, epoch: usize| TimeMark { time, epoch };

    // Before the first epoch of its file, and behind the last one.
    file.marks = vec![mark(time(0), 0), mark(time(9), 10)];
    let places = |parts: Vec<RinexObs>| -> Vec<usize> {
        join_obs(parts).marks.iter().map(|m| m.epoch).collect()
    };
    let mut rest = whole.clone();
    rest.marks.clear();
    assert_eq!(places(vec![file, rest.clone()]), [0, 10]);

    // A file with no epoch: before all, on an epoch, between two and behind all.
    let mut empty = retain(whole.clone(), |_| false);
    let after = |epoch: usize, seconds: f64| time(epoch) + seconds;
    empty.marks = vec![
        mark(after(0, -0.5), 0),
        mark(time(0), 0),
        mark(time(5), 0),
        mark(after(5, 0.5), 0),
        mark(after(last - 1, 0.5), 0),
    ];
    assert_eq!(places(vec![rest, empty.clone()]), [0, 0, 5, 6, last]);
    assert_eq!(places(vec![empty]), [0; 5]);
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
    assert_own_values(&joined, &[&first, &second]);
}
