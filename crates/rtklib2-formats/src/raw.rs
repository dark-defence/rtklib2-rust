//! The events of a raw receiver decoder and the trait of such a decoder.
//!
//! A raw decoder takes the bytes of a log or of a stream of one receiver format and
//! gives [`RawEvent`] values: observation epochs and navigation data. The session of
//! `rtklib2-stream` uses it; the converter is to use it. So the routing from bytes to
//! events has one owner per format. The first owner is
//! [`UbxDecoder`](crate::ubx::decoder::UbxDecoder).
//!
//! C: `input_raw` and `input_rawf` (`src/rcvraw.c`) pick the decoder by format; the
//! result of a call is a code, and the data stay in `raw_t`. Here the data come as events.

use alloc::vec::Vec;

use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::Satellite;

use crate::navmsg::NavEvent;

/// One result of a raw decoder, in the order of the input.
///
/// More variants come with later formats (RTCM 3 station data), so the enum is
/// `#[non_exhaustive]`: a `match` needs an arm for the rest.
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
}

/// A decoder from the bytes of one raw receiver format to [`RawEvent`] values.
pub trait RawDecoder {
    /// Appends the events of the frames that are complete now to `out`; `out` is not
    /// cleared. The result does not depend on how the stream is split into pieces.
    fn push_bytes(&mut self, bytes: &[u8], out: &mut Vec<RawEvent>);

    /// The GLONASS frequency channel number (-7 to 6) that the receiver reported for a
    /// satellite, or `None` when it reported none. The converter needs it for the header
    /// line `GLONASS SLOT / FRQ #`.
    fn glonass_channel(&self, satellite: Satellite) -> Option<i32>;
}
