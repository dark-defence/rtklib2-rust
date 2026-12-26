// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! Shared observation input and channel store of RTCM encoders.

use super::encoder::{Rtcm3Encoder, round_i64};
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
    /// Current stream time for headers; records keep their own time for history.
    pub(super) header_time: Option<Time>,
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
    /// Headers and history use `epoch.time`; any stream header override is cleared.
    pub fn set_observations(&mut self, epoch: ObsEpoch) -> Result<(), Error> {
        self.set_observation_input(epoch, None)
    }

    /// Stream transfer keeps current header time separate from retained record time.
    /// Validation failure changes neither time, observations nor encoder history.
    pub(super) fn set_conversion_observations(
        &mut self,
        epoch: ObsEpoch,
        header_time: Time,
    ) -> Result<(), Error> {
        self.set_observation_input(epoch, Some(header_time))
    }

    fn set_observation_input(
        &mut self,
        epoch: ObsEpoch,
        header_time: Option<Time>,
    ) -> Result<(), Error> {
        validate(&epoch)?;
        self.observations.epoch = Some(epoch);
        self.observations.header_time = header_time;
        Ok(())
    }

    /// Sets low three bits of issue of data station. No automatic increment; a new encoder
    /// starts at 0.
    pub fn set_issue_of_data_station(&mut self, value: u8) {
        self.observations.issue = value & ((1 << ISSUE_BITS) - 1);
    }

    /// Stores GLONASS channel without changing last ephemeris satellite.
    ///
    /// Stored ephemeris wins over this table. Keeps decoder channel values, including
    /// values outside physical FDMA range. A wrong system or an overflowing table offset
    /// gives [`Error::Rtcm3`] with number 0, unchanged state.
    pub fn set_glonass_channel(&mut self, satellite: Satellite, channel: i32) -> Result<(), Error> {
        if satellite.system() != System::Glonass {
            return Err(Error::Rtcm3 {
                number: 0,
                reason: "channel needs a GLONASS satellite",
            });
        }
        // The table stores channel + 8.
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

/// Phase and lock time history, keyed by satellite and original observation slot.
pub(super) type History = BTreeMap<(Satellite, usize), SlotHistory>;

#[derive(Clone, Debug, Default)]
pub(super) struct SlotHistory {
    pub(super) phase_offset: f64,
    pub(super) lock_start: Option<Time>,
}

impl SlotHistory {
    /// Lock time in seconds, also shared with legacy lock time.
    pub(super) fn lock_elapsed(&mut self, time: Time, slip: bool) -> f64 {
        let start = self.lock_start.get_or_insert(time);
        if start.secs() == 0 || slip {
            *start = time;
        }
        time - *start
    }

    /// Lock time: same start, integer seconds toward zero. Returns `None` when the cast to
    /// a 32-bit integer is undefined.
    pub(super) fn lock_seconds(&mut self, time: Time, slip: bool) -> Option<i32> {
        let elapsed = self.lock_elapsed(time, slip);
        (elapsed > f64::from(i32::MIN) - 1.0 && elapsed < f64::from(i32::MAX) + 1.0)
            .then_some(elapsed as i32)
    }
}

impl Rtcm3Encoder {
    /// The channel field: channel plus 7, or -1. Wide addition keeps defined low field
    /// bits at integer limits.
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

/// Finite observation input, using zero for a missing measurement.
pub(super) fn value(value: Option<f64>) -> f64 {
    value.filter(|x| x.is_finite()).unwrap_or(0.0)
}
pub(super) fn float_value(input: Option<f64>) -> f64 {
    value(input.map(|x| f64::from(x as f32)))
}
/// Guards the rounding cast to a 32-bit integer.
pub(super) fn round_c(value: f64) -> Option<i32> {
    i32::try_from(round_i64(value)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navmsg::bits::get_bitu;
    use rtklib2_core::obs::{SatObs, SignalObs};
    use rtklib2_core::signal::Code;

    fn assert_history(actual: &History, expected: &History) {
        assert_eq!(actual.len(), expected.len());
        for (key, before) in expected {
            let after = &actual[key];
            assert_eq!(after.phase_offset, before.phase_offset);
            assert_eq!(after.lock_start, before.lock_start);
        }
    }

    /// Observation input of the conversion is atomic, and the direct setter clears the
    /// header time. Source of the expected values: the documentation of
    /// `Rtcm3Encoder::set_observations` and the comment of `set_conversion_observations`.
    #[test]
    fn conversion_observation_input_is_atomic_and_direct_setter_clears_header_time() {
        let time = Time::from_gps_week(2400, 1000.0).unwrap();
        let epoch = ObsEpoch {
            time,
            satellites: vec![SatObs {
                satellite: Satellite::new(System::Gps, 3).unwrap(),
                signals: vec![SignalObs {
                    code: Code::L1C,
                    source_slot: Some(0),
                    pseudorange: Some(21_000_000.0),
                    phase: Some(110_000_000.0),
                    doppler: None,
                    snr: Some(45.0),
                    lli: 0,
                    ..SignalObs::new(Code::L1C)
                }],
            }],
            code_selection: None,
        };
        let mut encoder = Rtcm3Encoder::new();
        assert!(encoder.observations.header_time.is_none());
        encoder
            .set_conversion_observations(epoch.clone(), time + 17.0)
            .unwrap();
        let encoded = encoder.encode(1004, false).unwrap();
        assert_eq!(get_bitu(encoded.buff(), 48, 30), Some(1_017_000));
        encoder.encode_msm(1077, false).unwrap();
        let saved = encoder.observations.clone();
        for (slot, conversion) in [
            (None, false),
            (Some(SLOTS), false),
            (None, true),
            (Some(SLOTS), true),
        ] {
            let mut invalid = epoch.clone();
            invalid.satellites[0].signals[0].source_slot = slot;
            let result = if conversion {
                encoder.set_conversion_observations(invalid, time + 35.0)
            } else {
                encoder.set_observations(invalid)
            };
            assert!(result.is_err());
            assert_eq!(encoder.observations.epoch, saved.epoch);
            assert_eq!(encoder.observations.header_time, saved.header_time);
            assert_history(&encoder.observations.history, &saved.history);
        }
        encoder.set_observations(epoch.clone()).unwrap();
        assert!(encoder.observations.header_time.is_none());
        assert_eq!(encoder.observations.epoch, Some(epoch));
        assert_history(&encoder.observations.history, &saved.history);
        for number in [1004, 1074, 1077] {
            let direct = encoder.encode(number, false).unwrap();
            assert_eq!(get_bitu(direct.buff(), 48, 30), Some(1_000_000));
        }
        let direct_split = encoder.encode_msm(1077, false).unwrap();
        assert_eq!(get_bitu(direct_split[0].buff(), 48, 30), Some(1_000_000));
    }
}
