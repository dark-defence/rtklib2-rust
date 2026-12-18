// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! Shared observation input and channel store of RTCM encoders.

use super::encoder::Rtcm3Encoder;
use super::msm::{CHANNEL_OFFSET, ISSUE_BITS};
use super::obs::SLOTS;
use crate::Error;
use alloc::collections::BTreeMap;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

#[derive(Clone, Debug, Default)]
pub(super) struct ObservationEncoder {
    pub(super) epoch: Option<ObsEpoch>,
    pub(super) channels: BTreeMap<Satellite, i32>,
    pub(super) issue: u8,
    pub(super) history: History,
}

/// Validates final source slots before replacing input or writing history.
fn validate(epoch: &ObsEpoch) -> Result<(), Error> {
    for satellite in &epoch.satellites {
        if satellite
            .signals
            .iter()
            .any(|signal| signal.source_slot.is_some_and(|j| j >= SLOTS))
        {
            return Err(Error::Rtcm3 {
                number: 0,
                reason: "source slot is outside the RTCM slot domain",
            });
        }
        if !satellite.signals.is_empty()
            && !satellite
                .signals
                .iter()
                .any(|signal| signal.source_slot.is_some())
        {
            return Err(Error::Rtcm3 {
                number: 0,
                reason: "observations need final source slots",
            });
        }
    }
    Ok(())
}

impl Rtcm3Encoder {
    /// Stores current observations, keeping phase and lock history, station and navigation.
    ///
    /// Final source slots are required. Uses [`rtklib2_core::obs::SatObs::source_signal`],
    /// including holes and extra slots. Raw records and positioning selection stay intact.
    /// Gives [`Error::Rtcm3`] with number 0 for missing or out-of-range slots. On error,
    /// current input and history stay unchanged. A stored empty epoch is valid input.
    pub fn set_observations(&mut self, epoch: ObsEpoch) -> Result<(), Error> {
        validate(&epoch)?;
        self.observations.epoch = Some(epoch);
        Ok(())
    }

    /// Sets low three bits of issue of data station (C `seqno`, `src/rtcm3e.c:2160`).
    /// No automatic increment; a new encoder starts at 0.
    pub fn set_issue_of_data_station(&mut self, value: u8) {
        self.observations.issue = value & ((1 << ISSUE_BITS) - 1);
    }

    /// Stores GLONASS channel without changing last ephemeris satellite.
    ///
    /// Stored ephemeris wins over this table (`src/rtcm3e.c:116-130`). Keeps decoder
    /// channel values, including values outside physical FDMA range. A wrong system or
    /// an overflowing C table offset gives [`Error::Rtcm3`] with number 0, unchanged state.
    pub fn set_glonass_channel(&mut self, satellite: Satellite, channel: i32) -> Result<(), Error> {
        if satellite.system() != System::Glonass {
            return Err(Error::Rtcm3 {
                number: 0,
                reason: "channel needs a GLONASS satellite",
            });
        }
        // C stores channel + 8 (`src/rtcm3e.c:126-127`).
        if channel.checked_add(CHANNEL_OFFSET + 1).is_none() {
            return Err(Error::Rtcm3 {
                number: 0,
                reason: "GLONASS channel table offset overflows",
            });
        }
        self.observations.channels.insert(satellite, channel);
        Ok(())
    }
}

/// C `cp` and `lltime`, keyed by satellite and original observation slot.
pub(super) type History = BTreeMap<(Satellite, usize), SlotHistory>;

#[derive(Clone, Debug, Default)]
pub(super) struct SlotHistory {
    pub(super) phase_offset: f64,
    pub(super) lock_start: Option<Time>,
}

impl SlotHistory {
    /// C `locktime_d` (`src/rtcm3e.c:110-114`), also shared with legacy lock time.
    pub(super) fn lock_elapsed(&mut self, time: Time, slip: bool) -> f64 {
        let start = self.lock_start.get_or_insert(time);
        if start.secs() == 0 || slip {
            *start = time;
        }
        time - *start
    }
}

impl Rtcm3Encoder {
    /// C `fcn_glo` (`src/rtcm3e.c:116-130`): channel plus 7, or -1.
    /// Wide addition keeps defined low field bits at integer limits.
    pub(super) fn fcn_glo(&self, satellite: Satellite) -> i64 {
        if satellite.system() != System::Glonass {
            return -1;
        }
        if let Some(ephemeris) = self.ephemerides.glonass_of(satellite) {
            return i64::from(ephemeris.channel) + i64::from(CHANNEL_OFFSET);
        }
        self.observations
            .channels
            .get(&satellite)
            .filter(|&&channel| i64::from(channel) + i64::from(CHANNEL_OFFSET) + 1 > 0)
            .map_or(-1, |&channel| {
                i64::from(channel) + i64::from(CHANNEL_OFFSET)
            })
    }
}
