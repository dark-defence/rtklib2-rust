// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! What the observation reader keeps, and the joining of files: the time span and step, the
//! slip flags of the epochs that are left out, and the signals for the positioning engines.

use super::obs::{RinexObs, sort_epochs};
use crate::DTTOL;
use crate::convert::screen::screent;
use crate::ubx::rawx::LLI_SLIP;
use rtklib2_core::obs::{CodeSelection, ObsEpoch, SatObs, TimeMark};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use std::cmp::Ordering;
use std::collections::BTreeSet;

/// What [`read_obs_with`](super::read_obs_with) keeps of a file.
///
/// The default keeps every epoch and every signal. An epoch is kept when its time is
/// `start` minus 0.025 s or later, earlier than `end` plus 0.025 s, and, with an
/// `interval`, its second of the GPS week plus 0.025 s is at most 0.05 s above a multiple
/// of `interval` (the RTKLIB-EX rule).
///
/// ```
/// use rtklib2_formats::rinex::ObsReadOptions;
///
/// let mut options = ObsReadOptions::default();
/// options.interval = Some(30.0);
/// assert_eq!(options.start, None);
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct ObsReadOptions {
    /// First time to keep (GPST). `None`: from the start of the file.
    pub start: Option<Time>,
    /// Last time to keep (GPST). `None`: to the end of the file.
    pub end: Option<Time>,
    /// Step of the epochs (s). `None`, or 0 or less: every epoch. NaN: no epoch. A step
    /// longer than a week, also infinity, keeps only the epochs in the first 0.025 s of a
    /// GPS week.
    pub interval: Option<f64>,
    /// Keep only the signals that the positioning engines can use: those whose code is in
    /// the [`ObsEpoch::code_selection`] of the epoch. An epoch with no selection (RINEX
    /// 2.11 and lower) keeps all. The results of the engines do not change.
    pub engine_signals_only: bool,
}

impl ObsReadOptions {
    /// Whether this time (GPST) is inside `start` to `end`, whatever the step.
    pub(super) fn in_span(&self, time: Time) -> bool {
        screent(time, self.start, self.end, None)
    }

    /// Whether an epoch of this time (GPST) is kept.
    pub(super) fn keeps(&self, time: Time) -> bool {
        screent(time, self.start, self.end, self.interval)
    }
}

/// The order of two times. A difference that has no order (NaN) counts as equal, so a sort
/// never panics.
pub(super) fn time_order(a: Time, b: Time) -> Ordering {
    (a - b).partial_cmp(&0.0).unwrap_or(Ordering::Equal)
}

/// Slip flags of the epochs that were left out, until a kept epoch takes them.
///
/// The flag of a signal that was left out goes to the next kept record of the same
/// satellite and code that has a phase. The half cycle bit is not carried. RTKLIB-EX
/// drops the flag at the first kept record, also when it has no phase (known difference
/// KD-PP5 of [`read_obs_with`](super::read_obs_with)).
#[derive(Default)]
pub(super) struct SlipHold(BTreeSet<(Satellite, Code)>);

impl SlipHold {
    /// Takes the slip flags of an epoch that is left out.
    pub(super) fn hold(&mut self, satellites: &[SatObs]) {
        for sat in satellites {
            for signal in sat.signals.iter().filter(|s| s.lli & LLI_SLIP != 0) {
                self.0.insert((sat.satellite, signal.code));
            }
        }
    }

    /// Sets the held flags on the phases of a kept epoch.
    pub(super) fn restore(&mut self, satellites: &mut [SatObs]) {
        for sat in satellites {
            for signal in sat.signals.iter_mut().filter(|s| s.phase.is_some()) {
                if self.0.remove(&(sat.satellite, signal.code)) {
                    signal.lli |= LLI_SLIP;
                }
            }
        }
    }
}

/// Drops the signals that the code selection of the epoch does not hold and gives back the
/// unused space.
pub(super) fn keep_engine_signals(epoch: &mut ObsEpoch) {
    if let Some(selection) = epoch.code_selection {
        for sat in &mut epoch.satellites {
            let system = sat.satellite.system();
            sat.signals.retain(|signal| {
                (0..CodeSelection::FREQUENCY_INDEXES)
                    .any(|index| selection.code(system, index) == Some(signal.code))
            });
        }
    }
    for sat in &mut epoch.satellites {
        sat.signals.shrink_to_fit();
    }
    epoch.satellites.shrink_to_fit();
}

/// The place in its file of a mark that stands behind the first epoch.
const LATE_MARK_FILE_PLACE: usize = 1;

/// Joins the files of one receiver into one list of epochs in time order.
///
/// - Epochs of different files that are at most 0.025 s apart become one epoch, with the
///   time of the first of these files. Two epochs of one file are never joined.
/// - A satellite that two files give in one epoch: the first file wins (known difference
///   K19 of [`read_obs`](super::read_obs)). This holds also when the files have other codes
///   for the satellite, so do not join two versions of one recording.
/// - Every satellite that a file gives in an epoch is in the joined epoch, with the values
///   of its own file. The code selection goes system by system: the first file that gives a
///   satellite of a system gives the selection of that system.
/// - The files can choose other codes of a system, or one file has a selection (a version
///   later than 2.11) and another one has none. Then, in that epoch, each satellite keeps
///   only the signals of the selection of its own file (as with
///   [`ObsReadOptions::engine_signals_only`]), and the joined epoch has no selection. The
///   signals that are dropped are signals that the positioning engines do not read.
/// - [`RinexObs::station`] is the one of the last file, whole. [`RinexObs::version`] is
///   the one of the first file (0.0 for no file). The counts are added up.
/// - [`RinexObs::marks`] follow their epochs, in the order of the files. A mark with no
///   epoch after it in its file goes to the next joined epoch after the last epoch of that
///   file.
/// - The marks of a file with no epoch go by their time: behind the joined epochs that are
///   earlier than the mark.
/// - In a file behind another one with epochs, a mark that is earlier than the first epoch
///   of its file goes to that epoch, also when it stands behind the first or the second
///   epoch of the file. Behind a later epoch it keeps the place that the reader gave it.
/// - KD-PP19: for such a mark behind the second epoch of its file RTKLIB-EX goes back by
///   one epoch only. The position of the mark is then drawn back from the first two epochs
///   of that file; here it lies between the last epoch before the file and its first one.
///
/// One file is given back with its epochs sorted by time (stable).
///
/// ```
/// use rtklib2_formats::rinex::join_obs;
///
/// assert!(join_obs(Vec::new()).epochs.is_empty());
/// ```
pub fn join_obs(parts: Vec<RinexObs>) -> RinexObs {
    let version = parts.first().map_or(0.0, |part| part.version);
    let station = parts
        .last()
        .map_or_else(Default::default, |part| part.station.clone());
    let (mut skipped_records, mut unread_values) = (0_usize, 0_usize);
    let mut all = Vec::new();
    // Of each epoch of `all`: the number of its file.
    let mut file_of = Vec::new();
    // Of each file: the range of its epochs in `all`, the time of its first one, and its
    // marks.
    let mut marked = Vec::new();
    for (file, part) in parts.into_iter().enumerate() {
        skipped_records = skipped_records.saturating_add(part.skipped_records);
        unread_values = unread_values.saturating_add(part.unread_values);
        let first = all.len();
        all.extend(part.epochs);
        file_of.resize(all.len(), file);
        let start = all.get(first).map(|epoch| epoch.time);
        marked.push((first..all.len(), start, part.marks));
    }
    let (sorted, places) = sort_epochs(all);
    let mut sorted_file = vec![0; sorted.len()];
    for (old, &new) in places.iter().enumerate() {
        if let (Some(target), Some(&file)) = (sorted_file.get_mut(new), file_of.get(old)) {
            *target = file;
        }
    }
    let (epochs, groups) = merge_epochs(sorted.into_iter().zip(sorted_file));
    // The joined epoch of the epoch `old` of `all`.
    let joined = |old: usize| places.get(old).and_then(|&new| groups.get(new)).copied();
    let mut marks = Vec::new();
    for (range, start, part_marks) in marked {
        // The place behind the last epoch of this file, found once for all its marks.
        let behind = range.clone().filter_map(joined).max().map(|last| last + 1);
        for mark in part_marks {
            let inside = range.start.saturating_add(mark.epoch);
            // The reader puts a mark behind the first epoch of its file when it stands there,
            // or behind the second one with an earlier time. In a later file the files before
            // it have epochs, so such a mark that is earlier than the first epoch goes there.
            let late = range.start > 0
                && mark.epoch == LATE_MARK_FILE_PLACE
                && start.is_some_and(|start| mark.time - start < 0.0);
            let epoch = if late {
                joined(range.start)
            } else if range.contains(&inside) {
                joined(inside)
            } else if range.is_empty() {
                // A file with no epoch: the place comes from the time. The joined epochs
                // are in time order.
                Some(epochs.partition_point(|e| e.time - mark.time < 0.0))
            } else {
                behind
            };
            let epoch = epoch.unwrap_or(epochs.len());
            marks.push(TimeMark { epoch, ..mark });
        }
    }
    RinexObs {
        version,
        epochs,
        skipped_records,
        unread_values,
        station,
        marks,
    }
}

/// Joins the epochs of different files that are close in time. The input is in time order,
/// each epoch with the number of its file. Gives the joined epochs and, for each input
/// epoch, its place in them.
fn merge_epochs(sorted: impl Iterator<Item = (ObsEpoch, usize)>) -> (Vec<ObsEpoch>, Vec<usize>) {
    let mut groups: Vec<Vec<(usize, ObsEpoch)>> = Vec::new();
    for (epoch, file) in sorted {
        match groups.last_mut() {
            Some(group)
                if group
                    .first()
                    .is_some_and(|(_, first)| epoch.time - first.time <= DTTOL)
                    && group.iter().all(|&(other, _)| other != file) =>
            {
                group.push((file, epoch));
            }
            _ => groups.push(vec![(file, epoch)]),
        }
    }
    let mut epochs = Vec::new();
    let mut places = Vec::new();
    for mut group in groups {
        // The members of a group stand side by side in the input.
        places.resize(places.len() + group.len(), epochs.len());
        group.sort_by_key(|&(file, _)| file);
        let mut group = group.into_iter().map(|(_, epoch)| epoch);
        if let Some(mut first) = group.next() {
            for other in group {
                add_file_epoch(&mut first, other);
            }
            epochs.push(first);
        }
    }
    (epochs, places)
}

/// Adds the satellites of the epoch of a later file, by the rules of [`join_obs`].
fn add_file_epoch(epoch: &mut ObsEpoch, mut other: ObsEpoch) {
    other.satellites.retain(|sat| {
        !epoch
            .satellites
            .iter()
            .any(|s| s.satellite == sat.satellite)
    });
    if other.satellites.is_empty() {
        return;
    }
    let owned: BTreeSet<System> = epoch
        .satellites
        .iter()
        .map(|sat| sat.satellite.system())
        .collect();
    let (mine, theirs) = (epoch.code_selection, other.code_selection);
    let fits = other.satellites.iter().all(|sat| {
        let system = sat.satellite.system();
        if owned.contains(&system) {
            same_choice(mine, theirs, system)
        } else {
            mine.is_some() == theirs.is_some()
        }
    });
    if !fits {
        // With one code for each frequency index, no selection finds the same values.
        keep_engine_signals(epoch);
        keep_engine_signals(&mut other);
        epoch.code_selection = None;
    } else if let (Some(mut joined), Some(theirs)) = (mine, theirs) {
        for sat in &other.satellites {
            let system = sat.satellite.system();
            if !owned.contains(&system) {
                // A list of the chosen codes alone gives the same choice.
                let codes: Vec<Code> = codes_of(theirs, system).flatten().collect();
                joined.select(system, &codes);
            }
        }
        epoch.code_selection = Some(joined);
    }
    epoch.satellites.append(&mut other.satellites);
    epoch.satellites.sort_by_key(|sat| sat.satellite);
    epoch.satellites.shrink_to_fit();
}

/// The selected code of each frequency index of a system.
fn codes_of(selection: CodeSelection, system: System) -> impl Iterator<Item = Option<Code>> {
    (0..CodeSelection::FREQUENCY_INDEXES).map(move |index| selection.code(system, index))
}

/// Whether two epochs choose the codes of a system in the same way.
fn same_choice(a: Option<CodeSelection>, b: Option<CodeSelection>, system: System) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => codes_of(a, system).eq(codes_of(b, system)),
        _ => false,
    }
}
