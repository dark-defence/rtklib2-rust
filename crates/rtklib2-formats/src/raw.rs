//! The events of a raw receiver decoder and the trait of such a decoder.
//!
//! A raw decoder takes the bytes of a log or of a stream of one receiver format and
//! gives [`RawEvent`] values: observation epochs, navigation data, stations and time
//! marks. The session of `rtklib2-stream` uses it. So the routing from bytes to events
//! has one owner per format. The first owner is
//! [`UbxDecoder`](crate::ubx::decoder::UbxDecoder).
//!
//! C: `input_raw` and `input_rawf` (`src/rcvraw.c`) pick the decoder by format; the
//! result of a call is a code, and the data stay in `raw_t`. Here the data come as events.

use alloc::vec::Vec;

use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::Satellite;
use rtklib2_core::time::Time;

use crate::navmsg::NavEvent;
use crate::rtcm3::StationInfo;

/// One result of a raw decoder, in the order of the input.
///
/// The enum is `#[non_exhaustive]`: a later version may add variants, so a
/// `match` needs an arm for the rest.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "an event is moved once to the caller; a Box would add one allocation per event"
)]
pub enum RawEvent {
    /// One epoch of observations.
    Epoch(ObsEpoch),
    /// One result of a navigation message decoder.
    Navigation(NavEvent),
    /// Station metadata after an RTCM station message (C type 5). This is not a
    /// RINEX flag-5 time mark.
    Station(StationInfo),
    /// One time mark message (UBX-TIM-TM2); it does not move the time of the decoder
    /// (C type 0).
    TimeMark(TimeMark),
}

/// A time mark of the receiver: one UBX-TIM-TM2 message. C keeps it in `raw->obs`:
/// the event flag, the event time and the time valid bit of the first slot
/// (`src/rcv/ublox.c:1346-1357`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeMark {
    /// GPS time of the new falling edge. `None`: the message has no new falling edge,
    /// and a mark that waits for the next epoch is dropped (C event flag 0).
    pub falling_edge: Option<Time>,
    /// The receiver marks the time as valid (C `timevalid`).
    pub time_valid: bool,
}

impl TimeMark {
    /// A time mark with these values, for a caller that writes the marks of its own
    /// source with [`write_obs_epoch_with_mark`](crate::rinex::write_obs_epoch_with_mark).
    pub const fn new(falling_edge: Option<Time>, time_valid: bool) -> TimeMark {
        TimeMark {
            falling_edge,
            time_valid,
        }
    }
}

/// A decoder from the bytes of one raw receiver format to [`RawEvent`] values.
pub trait RawDecoder {
    /// Appends the events of the frames that are complete now to `out`; `out` is not
    /// cleared. The result does not depend on how the stream is split into pieces.
    fn push_bytes(&mut self, bytes: &[u8], out: &mut Vec<RawEvent>);

    /// GLONASS frequency channel reported for a satellite, or `None`. UBX reports
    /// -7 to 6; RTCM legacy observations can report -7 to 24. This is the observation
    /// table, before the converter header's ephemeris precedence.
    fn glonass_channel(&self, satellite: Satellite) -> Option<i32>;
}
