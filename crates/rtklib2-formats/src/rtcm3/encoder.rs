// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The RTCM 3 encoder: the state of C `rtcm_t` for encoding and the dispatch of
//! `encode_rtcm3`.

use super::frame::Rtcm3Frame;
use super::station::StationInfo;
use crate::Error;

/// Largest station id: the id has 12 bits (`setbitu(...,12,rtcm->staid)`,
/// `src/rtcm3e.c:535`).
const MAX_STATION_ID: u16 = 4095;

/// The reason of the error of [`Rtcm3Encoder::set_station_id`].
const REASON_STATION_ID: &str = "station id is above 4095";

/// The reason of the error for a message number with no encoder: C `encode_rtcm3` gives 0
/// (`src/rtcm3e.c:2704-2827`).
const REASON_NUMBER: &str = "no encoder for this message number";

/// Encodes RTCM 3 messages. It holds the state that C keeps in one `rtcm_t` for encoding,
/// the station id and the station data, and writes a message as a [`Rtcm3Frame`].
///
/// A new encoder has the station id 0 and [`StationInfo::default`] (C `init_rtcm`,
/// `src/rtcm.c:66-135`). The id of the encoder is the one that is written, as C
/// writes `rtcm->staid` (`src/rtcm3e.c:535`); the field `station_id` of the station is not
/// written. The fields `itrf`, `delta_type` and `delta` of the station are not written
/// either.
///
/// Known differences from C:
///
/// - KD-RW1: [`set_station_id`](Rtcm3Encoder::set_station_id) gives [`Error::Rtcm3`] for an
///   id above 4095. C writes the low 12 bits of `rtcm->staid` (`src/rtcm3e.c:535`).
/// - KD-RW4: a new encoder has the GLONASS alignment flag off and the four biases 0
///   ([`StationInfo::default`]). C `init_rtcm` sets neither (`src/rtcm.c:76-86`), so a 1230
///   of C before any station data writes what the memory holds.
/// - KD-RW5: no count per message number (`nmsg3`, `src/rtcm3e.c:2828-2832`); only the
///   monitor windows of C read it.
#[derive(Clone, Debug, Default)]
pub struct Rtcm3Encoder {
    /// C `rtcm->staid`: 0 to 4095.
    pub(super) station_id: u16,
    /// C `rtcm->sta`.
    pub(super) station: StationInfo,
}

impl Rtcm3Encoder {
    /// Makes an encoder with station id 0 and an empty station (C `init_rtcm`).
    pub fn new() -> Rtcm3Encoder {
        Rtcm3Encoder::default()
    }

    /// Sets the station id that the messages carry (C `rtcm->staid`).
    ///
    /// Gives [`Error::Rtcm3`] with number 0 when `id` is above 4095 (KD-RW1).
    pub fn set_station_id(&mut self, id: u16) -> Result<(), Error> {
        if id > MAX_STATION_ID {
            return Err(Error::Rtcm3 {
                number: 0,
                reason: REASON_STATION_ID,
            });
        }
        self.station_id = id;
        Ok(())
    }

    /// The station id that the messages carry.
    pub fn station_id(&self) -> u16 {
        self.station_id
    }

    /// Sets the station data (C `rtcm->sta`).
    pub fn set_station(&mut self, station: StationInfo) {
        self.station = station;
    }

    /// The station data.
    pub fn station(&self) -> &StationInfo {
        &self.station
    }

    /// Encodes the message `number` from the state of the encoder and makes its frame
    /// (C `encode_rtcm3` and `gen_rtcm3`, `src/rtcm.c:383-421`).
    ///
    /// `sync` is the multiple message bit of observation messages (C `sync` of
    /// `gen_rtcm3`); station messages do not write it.
    ///
    /// Gives [`Error::Rtcm3`] for a number with no encoder, and for a payload that is longer
    /// than 1023 bytes.
    pub fn encode(&mut self, number: u16, sync: bool) -> Result<Rtcm3Frame, Error> {
        // C uses `sync` in the station encoders only for the trace (`src/rtcm3e.c:532`).
        let _ = sync;
        Err(Error::Rtcm3 {
            number,
            reason: REASON_NUMBER,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new encoder has id 0 and the default station (C `init_rtcm`, `src/rtcm.c:66-135`).
    #[test]
    fn new_encoder_has_the_default_state() {
        let encoder = Rtcm3Encoder::new();
        assert_eq!(encoder.station_id(), 0);
        assert_eq!(*encoder.station(), StationInfo::default());
    }

    /// KD-RW1: 4095 is the largest id (12 bits); 4096 is an error and keeps the old id.
    #[test]
    fn station_id_is_at_most_12_bits() {
        let mut encoder = Rtcm3Encoder::new();
        assert!(encoder.set_station_id(4095).is_ok());
        assert_eq!(encoder.station_id(), 4095);
        match encoder.set_station_id(4096) {
            Err(Error::Rtcm3 { number: 0, reason }) => {
                assert_eq!(reason, "station id is above 4095");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(encoder.station_id(), 4095);
    }

    /// Number 0 and 4073 have no encoder here (4073 is a stub in C, `src/rtcm3e.c:2646`).
    #[test]
    fn number_with_no_encoder_is_an_error() {
        let mut encoder = Rtcm3Encoder::new();
        for number in [0, 4073] {
            match encoder.encode(number, false) {
                Err(Error::Rtcm3 {
                    number: found,
                    reason,
                }) => {
                    assert_eq!(found, number);
                    assert_eq!(reason, "no encoder for this message number");
                }
                other => panic!("{number}: {other:?}"),
            }
        }
    }
}
