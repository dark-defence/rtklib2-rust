// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! What the PPP engine keeps for each satellite.

use crate::rtk::state::MAX_FREQUENCIES;
use crate::sat::Satellite;
use alloc::collections::BTreeMap;

/// The values of one satellite, by frequency slot; the ionosphere-free combination has
/// those of slot 0 only. The first group is of the current epoch and starts again in each
/// epoch, except the residuals of the slots after the first; the second one stays.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Track {
    pub(super) spp_valid: bool, // used by the single point position
    /// Azimuth and elevation (rad) of the single point position; `None` where it did not
    /// compute them (RTKLIB-EX holds 0, 0).
    pub(super) azel: Option<[f64; 2]>,
    /// Last code residual of each slot (m). RTKLIB-EX clears slot 0 in each epoch and
    /// keeps the last value of the others.
    pub(super) code_residual: [Option<f64>; MAX_FREQUENCIES],
    pub(super) phase_residual: [Option<f64>; MAX_FREQUENCIES], // as the code residual
    pub(super) valid: [bool; MAX_FREQUENCIES], // the phase was used in the last round
    pub(super) snr: [f32; MAX_FREQUENCIES],    // (dB-Hz)

    pub(super) slip: [bool; MAX_FREQUENCIES], // of the last bias update
    pub(super) lli: [u8; MAX_FREQUENCIES],    // flags of the last record with a phase
    pub(super) lock: [i32; MAX_FREQUENCIES],  // epochs with a used phase (wraps)
    pub(super) outage: [u32; MAX_FREQUENCIES], // bias updates without a used phase (wraps)
    pub(super) slip_count: [u32; MAX_FREQUENCIES], // (wraps)
    /// Rejected residuals (wraps). RTKLIB-EX counts a row under its frequency slot in the
    /// test before the update and under the row kind (0 phase, 1 code) after it.
    pub(super) reject_count: [u32; MAX_FREQUENCIES],
    pub(super) geometry_free: [f64; MAX_FREQUENCIES - 1], // (m); 0 is none
    pub(super) wide_lane: [f64; MAX_FREQUENCIES - 1],     // (m); 0 is none
    /// The wind-up of the phases (cycles) of the last computed value; kept for all epochs,
    /// so that the cycles stay whole.
    pub(super) windup: f64,
}

impl Track {
    /// Whether every float of the track is finite.
    fn is_finite(&self) -> bool {
        self.azel
            .iter()
            .flatten()
            .chain(self.code_residual.iter().flatten())
            .chain(self.phase_residual.iter().flatten())
            .chain(&self.geometry_free)
            .chain(&self.wide_lane)
            .chain(core::iter::once(&self.windup))
            .all(|v| v.is_finite())
            && self.snr.iter().all(|v| v.is_finite())
    }
}

/// The tracks of the satellites, made on first use. RTKLIB-EX adds 1 to the outage counters
/// of every satellite in each bias update, so a counter of a satellite that had no track is
/// the number of bias updates so far (0 for a slot without a bias).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Tracks {
    tracks: BTreeMap<Satellite, Track>,
    updates: u32,
    /// The number of slots with a bias, 0 before the first update.
    slots: usize,
}

impl Tracks {
    /// The track of a satellite, made when it is not there.
    pub(super) fn track_mut(&mut self, satellite: Satellite) -> &mut Track {
        let (updates, slots) = (self.updates, self.slots);
        let outage = core::array::from_fn(|f| if f < slots { updates } else { 0 });
        self.tracks.entry(satellite).or_insert_with(|| Track {
            outage,
            ..Track::default()
        })
    }

    /// The track of a satellite that has one.
    #[cfg(test)]
    pub(super) fn get(&self, satellite: Satellite) -> &Track {
        &self.tracks[&satellite]
    }

    /// The tracks in satellite order.
    pub(super) fn iter(&self) -> impl Iterator<Item = (&Satellite, &Track)> {
        self.tracks.iter()
    }

    /// The tracks in satellite order, for change.
    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = (&Satellite, &mut Track)> {
        self.tracks.iter_mut()
    }

    /// Clears the values of the last epoch.
    pub(super) fn start_epoch(&mut self) {
        for track in self.tracks.values_mut() {
            track.spp_valid = false;
            track.azel = None;
            track.code_residual[0] = None;
            track.phase_residual[0] = None;
            track.valid = [false; MAX_FREQUENCIES];
            track.snr = [0.0; MAX_FREQUENCIES];
        }
    }

    /// The outage counter of slot 0 of a satellite, also without a track.
    pub(super) fn outage(&self, satellite: Satellite) -> u32 {
        self.tracks
            .get(&satellite)
            .map_or(self.updates, |track| track.outage[0])
    }

    /// Counts one bias update of `slots` slots.
    pub(super) fn add_update(&mut self, slots: usize) {
        self.slots = slots;
        self.updates = self.updates.wrapping_add(1);
    }

    /// Whether every float of every track is finite.
    pub(super) fn is_finite(&self) -> bool {
        self.tracks.values().all(Track::is_finite)
    }
}
