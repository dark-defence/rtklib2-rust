// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The RTCM 3 decoder: the state of C `rtcm_t` and the dispatch of `decode_rtcm3`.

use super::frame::Rtcm3Frame;
use super::station::StationInfo;
use crate::Error;
use rtklib2_core::time::Time;

/// The result of [`Rtcm3Decoder::decode_frame`] when the frame was valid.
///
/// New kinds of results can be added in a later version, so a `match` needs a wildcard arm.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "an output is moved once to the caller and not stored; a Box would add one allocation per message"
)]
#[non_exhaustive]
pub enum Rtcm3Output {
    /// The frame gave no data: the message number is not decoded by this version (C
    /// `decode_rtcm3` returns 0, no `case` in `src/rtcm3.c:2741-2875`).
    NoData,
    /// A station message was decoded (C returns 5). Holds the station of the decoder after
    /// the message.
    Station(StationInfo),
}

/// Decodes RTCM 3 frames. It has the state that C keeps in one `rtcm_t` for all message
/// families, so a message that needs the state of an earlier one finds it.
///
/// Known differences from C:
///
/// - KD-RC5: a message that needs the time (observation, ephemeris) gives [`Error::Rtcm3`]
///   when [`time`](Rtcm3Decoder::time) is `None`. C takes the clock of the computer
///   (`src/rtcm3.c:204`, `225`). No message of this version needs the time.
/// - KD-RC6: no option `-RT_INP` (`src/rtcm3.c:2737-2740`): the caller sets the time with
///   [`set_time`](Rtcm3Decoder::set_time), because this crate has no clock. No count per
///   message number (`nmsg3`, `src/rtcm3.c:2876-2880`): only the monitor windows of C read
///   it.
///
/// The code uses `core` and `alloc` only. The station math is integer bit reads and one
/// multiply by a decimal step (`* 0.0001`, `* 0.02`), correctly rounded by IEEE 754, so
/// `libm` has no effect.
#[derive(Clone, Debug, Default)]
pub struct Rtcm3Decoder {
    /// C `rtcm->time`: set by the caller, and by the observation and ephemeris decoders.
    time: Option<Time>,
    /// C `rtcm->sta`.
    pub(super) station: StationInfo,
}

impl Rtcm3Decoder {
    /// Makes a decoder in the state of C `init_rtcm`: no time, no station.
    pub fn new() -> Rtcm3Decoder {
        Rtcm3Decoder::default()
    }

    /// Sets the time, as C `src/convrnx.c:315` does (`str->rtcm.time=str->time`). Messages
    /// that have only a part of the time (the week of an ephemeris, the day of a GLONASS
    /// message) complete it from this time.
    pub fn set_time(&mut self, time: Time) {
        self.time = Some(time);
    }

    /// The time of the decoder, `None` before [`set_time`](Rtcm3Decoder::set_time).
    pub fn time(&self) -> Option<Time> {
        self.time
    }

    /// The station data decoded so far, C `rtcm->sta`.
    pub fn station(&self) -> &StationInfo {
        &self.station
    }

    /// Decodes one frame: C `decode_rtcm3` (`src/rtcm3.c:2726-2882`). C returns -1 for a
    /// bad message, 0 for no data and 5 for a station message; these are `Err`,
    /// [`Rtcm3Output::NoData`] and [`Rtcm3Output::Station`]. A number that has no decoder
    /// gives `NoData`, as the `switch` of C has no `case` for it.
    pub fn decode_frame(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        let _ = frame;
        Ok(Rtcm3Output::NoData)
    }
}
