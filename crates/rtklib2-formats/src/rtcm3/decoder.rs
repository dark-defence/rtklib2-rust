// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The RTCM 3 decoder: its state and the dispatch of a frame by message number.
//!
//! The values of the constants of this module are RTKLIB-EX values, unless a doc says
//! otherwise.

use super::eph::{
    EphemerisTables, TYPE_1019, TYPE_1020, TYPE_1042, TYPE_1042_DRAFT, TYPE_1044, TYPE_1045,
    TYPE_1046,
};
use super::frame::{ReaderStats, Rtcm3Frame, Rtcm3Reader};
use super::legacy::{TYPE_1001, TYPE_1004, TYPE_1009, TYPE_1012};
use super::msm::{TYPE_MSM_FIRST, TYPE_MSM_LAST};
use super::obs::ObsState;
use super::options::Rtcm3Options;
use super::ssr::{SsrMessage, TYPE_4076};
use super::station::{
    StationInfo, TYPE_1005, TYPE_1006, TYPE_1007, TYPE_1008, TYPE_1033, TYPE_1230,
};
use crate::Error;
use crate::navmsg::NavEvent;
use crate::raw::{RawDecoder, RawEvent};
use alloc::vec::Vec;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::Satellite;
use rtklib2_core::time::Time;

/// The reason of an error for a message that needs the time when the decoder has none.
/// This text is of this crate.
pub(super) const REASON_NO_TIME: &str = "time of the decoder is not set";

/// The reason of an error for a time that is out of range. This text is of this crate.
const REASON_TIME: &str = "time out of range";

/// Byte-adapter counters. Direct [`Rtcm3Decoder::decode_frame`] errors remain typed
/// results; only the event adapter counts them.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rtcm3Stats {
    /// Frame-reader counters of [`RawDecoder::push_bytes`].
    pub reader: ReaderStats,
    /// Complete frames whose message decoder returned an error, including missing time.
    pub bad_messages: u64,
}

/// The error of message `number` whose time cannot be made.
pub(super) fn time_error(number: u16) -> Error {
    Error::Rtcm3 {
        number,
        reason: REASON_TIME,
    }
}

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
    /// The frame gave no data: the message has no decoder in this version (also a
    /// message 4076 of a subtype that has none), an epoch of
    /// observation messages goes on, an ephemeris equals the stored record of its satellite
    /// (not with the option `all_ephemerides`), or the option `galileo_inav_only` or
    /// `galileo_fnav_only` drops a 1045 or 1046 message. RTKLIB-EX also gives no data for a
    /// number it has no case for, and it decodes some other numbers that have no decoder
    /// here (for example 1013).
    NoData,
    /// A station message was decoded. Holds the station of the decoder after the message.
    Station(StationInfo),
    /// An observation epoch is complete: the last message of the epoch had no "more
    /// messages follow" flag. Holds the records of the epoch. 1001, 1003, 1009 and 1011 add
    /// no records, and after 1002 or 1010 the next message of the same time adds to the
    /// same records.
    Epoch(ObsEpoch),
    /// A new ephemeris was decoded: the record of one GPS, GLONASS, BeiDou, QZSS or Galileo
    /// satellite, or of an SBAS satellite for a 1019 with a PRN of 40 or more. A record
    /// equal to the last one of the satellite gives [`Rtcm3Output::NoData`], unless
    /// `all_ephemerides` is set. The field `ttr` (transmission time) of an `Ephemeris` is
    /// the time of the decoder at the frame ([`Rtcm3Decoder::time`]); an ephemeris message
    /// does not change that time.
    Navigation(NavEvent),
    /// A message of state space corrections.
    /// [`SsrMessage::apply`](super::SsrMessage::apply) puts them into a store of the
    /// caller.
    Corrections(SsrMessage),
}

/// Decodes RTCM 3 frames. It has one state for all message families, so a message that
/// needs the state of an earlier one finds it.
///
/// Known differences from RTKLIB-EX:
///
/// - KD-RC5: a message that needs the time (observation, ephemeris, corrections) gives [`Error::Rtcm3`]
///   when [`time`](Rtcm3Decoder::time) is `None`. RTKLIB-EX takes the clock of the
///   computer. The observation messages 1001 to 1004 and 1009 to 1012, the MSM messages and
///   the ephemeris messages 1019, 1020, 1042, 1044, 1045 and 1046 need it, and the
///   messages of state space corrections. Not 1045 with
///   the option `galileo_inav_only` and not 1046 with `galileo_fnav_only`: they give no
///   data before any use of the time. [`super::Rtcm3Converter`] supplies GPST lazily at
///   first actual time use instead.
/// - KD-RC6: no option `-RT_INP`: the caller sets the time with
///   [`set_time`](Rtcm3Decoder::set_time), because this crate has no clock; the option
///   text refuses `-RT_INP` (KD-RC7 of `Rtcm3Options::from_options`). No count per message
///   number; the RTKLIB-EX programs `rtkrcv` and `rtknavi` (monitor window) print it. No
///   signal text per system; only the monitor window of `rtknavi` shows it.
///
/// The code uses `core` and `alloc` only. The station math is integer bit reads and one
/// multiply by a decimal step (`* 0.0001`, `* 0.02`), correctly rounded by IEEE 754, so
/// `libm` has no effect.
#[derive(Clone, Debug, Default)]
pub struct Rtcm3Decoder {
    /// The time: set by the caller and by the observation decoders. The ephemeris decoders
    /// only read it.
    time: Option<Time>,
    /// Supplied clock for one stream decode, consumed only at first time use.
    fallback_time: Option<Time>,
    /// The active station id, 0 = none.
    pub(super) station_id: u16,
    /// The last observation message of an epoch was complete. Written by the observation
    /// decoders.
    pub(super) obs_complete: bool,
    /// The receiver options, read by every message decoder.
    pub(super) options: Rtcm3Options,
    /// The station data decoded so far.
    pub(super) station: StationInfo,
    /// The epoch under construction, the phase and lock time state of each satellite and
    /// the GLONASS channels.
    pub(super) obs: ObsState,
    /// The last ephemeris of each satellite.
    pub(super) ephemerides: EphemerisTables,
    reader: Rtcm3Reader,
    bad_messages: u64,
}

impl Rtcm3Decoder {
    /// Makes a decoder with no time and no station.
    pub fn new() -> Rtcm3Decoder {
        Rtcm3Decoder::default()
    }

    /// Sets the time. A message that has only a part of its time completes it from this
    /// time, as RTKLIB-EX does with the time of its decoder. The week of an ephemeris
    /// (1019, 1042, 1044) is completed from this time too; RTKLIB-EX takes the clock of
    /// the computer there (known differences KD-RE1 to KD-RE3 of the module documentation
    /// of `rtcm3/eph.rs`).
    pub fn set_time(&mut self, time: Time) {
        self.time = Some(time);
    }

    /// Current time, `None` until caller sets it or stream conversion first needs it.
    pub fn time(&self) -> Option<Time> {
        self.time
    }

    /// The time of the decoder, or the error of message `number` that needs it (KD-RC5).
    pub(super) fn time_for(&mut self, number: u16) -> Result<Time, Error> {
        if self.time.is_none() {
            self.time = self.fallback_time;
        }
        self.time.ok_or(Error::Rtcm3 {
            number,
            reason: REASON_NO_TIME,
        })
    }

    /// Sets the receiver options. They hold for every later frame. Default options give the
    /// decoder with an empty option text. Use [`Rtcm3Options::from_options`] to read the
    /// option text of RTKLIB-EX.
    pub fn set_options(&mut self, options: Rtcm3Options) {
        self.options = options;
    }

    /// The receiver options of the decoder.
    pub fn options(&self) -> &Rtcm3Options {
        &self.options
    }

    /// The station data decoded so far.
    pub fn station(&self) -> &StationInfo {
        &self.station
    }

    /// Active station ID, initially 0. Observation messages can change it without changing
    /// the saved station name of [`Self::station`].
    pub fn station_id(&self) -> u16 {
        self.station_id
    }

    /// Counters of the byte/event adapter. Frame-only decoding leaves reader counts zero.
    pub fn stats(&self) -> Rtcm3Stats {
        Rtcm3Stats {
            reader: self.reader.stats(),
            bad_messages: self.bad_messages,
        }
    }

    /// Shared frame-to-event route; malformed messages end a converter input call.
    pub(crate) fn push_frame(
        &mut self,
        frame: &Rtcm3Frame,
        out: &mut Vec<RawEvent>,
    ) -> Result<(), Error> {
        let event = match self.decode_frame(frame) {
            Ok(Rtcm3Output::NoData) => return Ok(()),
            Ok(Rtcm3Output::Epoch(epoch)) => RawEvent::Epoch(epoch),
            Ok(Rtcm3Output::Navigation(event)) => RawEvent::Navigation(event),
            Ok(Rtcm3Output::Station(station)) => RawEvent::Station(station),
            Ok(Rtcm3Output::Corrections(message)) => RawEvent::Corrections(message),
            Err(error) => {
                self.bad_messages += 1;
                return Err(error);
            }
        };
        out.push(event);
        Ok(())
    }

    /// Decodes one frame. A bad message gives `Err`; the other results are
    /// [`Rtcm3Output::NoData`], [`Rtcm3Output::Epoch`], [`Rtcm3Output::Navigation`],
    /// [`Rtcm3Output::Station`] and [`Rtcm3Output::Corrections`]. A number that has no
    /// decoder in this version gives `NoData`.
    pub fn decode_frame(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        let station = match frame.number() {
            TYPE_1005 => self.decode_1005(frame),
            TYPE_1006 => self.decode_1006(frame),
            TYPE_1007 => self.decode_1007(frame),
            TYPE_1008 => self.decode_1008(frame),
            TYPE_1033 => self.decode_1033(frame),
            TYPE_1230 => self.decode_1230(frame),
            TYPE_1001..=TYPE_1004 | TYPE_1009..=TYPE_1012 => return self.decode_legacy(frame),
            TYPE_1019 => return self.decode_1019(frame),
            TYPE_1020 => return self.decode_1020(frame),
            TYPE_1042 | TYPE_1042_DRAFT => return self.decode_1042(frame),
            TYPE_1044 => return self.decode_1044(frame),
            TYPE_1045 => return self.decode_1045(frame),
            TYPE_1046 => return self.decode_1046(frame),
            TYPE_MSM_FIRST..=TYPE_MSM_LAST => return self.decode_msm(frame),
            1057..=1068 | 1240..=1270 | TYPE_4076 => return self.decode_ssr(frame),
            _ => return Ok(Rtcm3Output::NoData),
        };
        station.map(|()| Rtcm3Output::Station(self.station.clone()))
    }

    /// Stream-only clock boundary. Same dispatch; station, unknown and skipped frames
    /// do not install time. Explicit time wins. No fallback survives this call.
    pub(super) fn decode_frame_at(
        &mut self,
        frame: &Rtcm3Frame,
        now_gpst: Time,
    ) -> Result<Rtcm3Output, Error> {
        self.fallback_time = Some(now_gpst);
        let result = self.decode_frame(frame);
        self.fallback_time = None;
        result
    }

    /// Checks the station id of a message: `false` when the message must be dropped.
    pub(super) fn test_station_id(&mut self, id: u16) -> bool {
        // option -STA=
        if self.options.station.is_some_and(|wanted| wanted != id) {
            return false;
        }
        // save the station id
        if self.station_id == 0 || self.obs_complete {
            self.station_id = id;
        } else if id != self.station_id {
            // reset the station id after an id error
            self.station_id = 0;
            return false;
        }
        true
    }
}

impl RawDecoder for Rtcm3Decoder {
    /// Append events in frame order. Set reference time first; missing-time and malformed
    /// message errors count in [`Rtcm3Stats::bad_messages`]. CRC recovery follows
    /// KD-RC1 of [`Rtcm3Reader`], including its within-input rewind limit.
    fn push_bytes(&mut self, bytes: &[u8], out: &mut Vec<RawEvent>) {
        self.reader.push(bytes);
        while let Some(frame) = self.reader.next_frame() {
            let _ = self.push_frame(&frame, out);
        }
    }

    fn glonass_channel(&self, satellite: Satellite) -> Option<i32> {
        Rtcm3Decoder::glonass_channel(self, satellite)
    }
}

#[cfg(test)]
mod tests {
    //! Test frames are made by a bit writer of the tests. Expected values are written by
    //! hand from the field scales of the module documentation, and the rules follow the
    //! RTKLIB-EX source (read), unless a test names another source.

    use super::*;
    use crate::navmsg::bits::set_bitu;

    /// A 1005 frame of station `id`: 19 bytes, the number 1005 (0x3ED) and the id in the 12
    /// bits after it; the other fields are 0.
    fn frame_1005(id: u32) -> Rtcm3Frame {
        let mut payload = [0_u8; 19];
        set_bitu(&mut payload, 0, 12, 1005).unwrap();
        set_bitu(&mut payload, 12, 12, id).unwrap();
        Rtcm3Frame::from_payload(&payload).unwrap()
    }

    /// A second id is an error and resets the id; the next message is taken as the first
    /// one.
    #[test]
    fn other_station_id_is_an_error_and_resets_the_id() {
        let mut decoder = Rtcm3Decoder::new();
        assert!(decoder.decode_frame(&frame_1005(611)).is_ok());
        assert_eq!(decoder.station().station_id, Some(611));
        let result = decoder.decode_frame(&frame_1005(612));
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1005, .. })));
        assert_eq!(decoder.station_id, 0);
        // the failed message did not change the station
        assert_eq!(decoder.station().station_id, Some(611));
        assert!(decoder.decode_frame(&frame_1005(612)).is_ok());
        assert_eq!(decoder.station().station_id, Some(612));
        assert_eq!(decoder.station_id, 612);
    }

    /// With `obs_complete` set, the decoder stores the new id.
    #[test]
    fn complete_observation_epoch_takes_the_new_id() {
        let mut decoder = Rtcm3Decoder::new();
        assert!(decoder.decode_frame(&frame_1005(611)).is_ok());
        decoder.obs_complete = true;
        assert!(decoder.decode_frame(&frame_1005(612)).is_ok());
        assert_eq!(decoder.station_id, 612);
    }

    /// Option `-STA=`: another id is an error and the id state stays.
    #[test]
    fn station_filter_drops_other_stations() {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_options(Rtcm3Options {
            station: Some(611),
            ..Rtcm3Options::default()
        });
        assert_eq!(decoder.options().station, Some(611));
        assert!(decoder.decode_frame(&frame_1005(612)).is_err());
        assert_eq!(decoder.station_id, 0);
        assert!(decoder.decode_frame(&frame_1005(611)).is_ok());
        decoder.set_options(Rtcm3Options::default());
        assert!(decoder.decode_frame(&frame_1005(611)).is_ok());
    }

    /// A number with no decoder gives no data, and the time can be set and read.
    #[test]
    fn unknown_number_gives_no_data() {
        let mut payload = [0_u8; 4];
        set_bitu(&mut payload, 0, 12, 1013).unwrap();
        let frame = Rtcm3Frame::from_payload(&payload).unwrap();
        let mut decoder = Rtcm3Decoder::new();
        assert!(matches!(
            decoder.decode_frame(&frame),
            Ok(Rtcm3Output::NoData)
        ));
        assert!(decoder.time().is_none());
        let time = Time::from_gps_week(1562, 515_220.0).unwrap();
        decoder.set_time(time);
        assert_eq!(
            decoder.time().map(Time::to_gps_week),
            Some((1562, 515_220.0))
        );
    }

    /// The byte adapter appends the station and counts malformed messages. The input holds
    /// a frame with a wrong CRC: the recovery is the known difference KD-RC1 of the
    /// documentation of `Rtcm3Reader`. Source of the expected values: the documentation of
    /// `RawDecoder::push_bytes` for `Rtcm3Decoder` and of `Rtcm3Stats`.
    #[test]
    fn byte_adapter_appends_station_and_counts_malformed_messages() {
        // Station 611, then short 1005 gives a length error. Reader CRC faults recover at
        // the next byte: KD-RC1 of `crate::rtcm3::Rtcm3Reader`.
        let frame = frame_1005(611);
        let short = Rtcm3Frame::from_payload(&[0x3e, 0xd0]).unwrap();
        let mut bad_crc = frame.to_bytes();
        *bad_crc.last_mut().unwrap() ^= 1;
        let bytes = [bad_crc, short.to_bytes(), frame.to_bytes()].concat();
        let mut decoder = Rtcm3Decoder::new();
        let mut events = vec![RawEvent::TimeMark(crate::raw::TimeMark::new(None, false))];
        for byte in bytes {
            decoder.push_bytes(&[byte], &mut events);
        }
        assert_eq!(events.len(), 2);
        assert!(
            matches!(&events[1], RawEvent::Station(station) if station.station_id == Some(611))
        );
        assert_eq!(decoder.station_id(), 611);
        assert_eq!(decoder.stats().reader.frames, 2);
        assert_eq!(decoder.stats().reader.bad_crc, 1);
        assert_eq!(decoder.stats().bad_messages, 1);
        assert!(decoder.decode_frame(&short).is_err());
        assert_eq!(decoder.stats().bad_messages, 1, "direct errors stay typed");
    }

    /// A message that needs the time counts as malformed when the decoder has no time:
    /// known difference KD-RC5 of the documentation of `Rtcm3Decoder`. Source of the
    /// expected values: the documentation of `RawDecoder::push_bytes` for `Rtcm3Decoder`
    /// (a missing time counts in `Rtcm3Stats::bad_messages`).
    #[test]
    fn byte_adapter_counts_missing_time_without_clock_fallback() {
        let mut payload = [0; 8];
        set_bitu(&mut payload, 0, 12, 1001).unwrap();
        let frame = Rtcm3Frame::from_payload(&payload).unwrap();
        let mut decoder = Rtcm3Decoder::new();
        assert!(matches!(
            decoder.decode_frame(&frame),
            Err(Error::Rtcm3 {
                reason: REASON_NO_TIME,
                ..
            })
        ));
        let mut events = Vec::new();
        decoder.push_bytes(&frame.to_bytes(), &mut events);
        assert_eq!(decoder.stats().bad_messages, 1);
        assert!(events.is_empty());
        assert!(decoder.time().is_none());
    }

    /// The time fallback of the conversion is scoped, and an explicit time wins. Source of
    /// the expected values: the comment of `Rtcm3Decoder::decode_frame_at` (a function of
    /// the crate, not of the public API) and the documentation of
    /// `Rtcm3Decoder::set_time`.
    #[test]
    fn conversion_time_fallback_is_scoped_and_explicit_time_wins() {
        let early = Time::from_gps_week(2400, 1000.0).unwrap();
        let late = early + 86_400.0;
        let mut decoder = Rtcm3Decoder::new();
        let short = Rtcm3Frame::from_payload(&[0x3f, 0xc0]).unwrap();
        assert!(decoder.decode_frame_at(&short, early).is_err());
        assert!(decoder.time().is_none());
        assert!(decoder.fallback_time.is_none());
        assert!(decoder.decode_frame_at(&frame_1005(611), early).is_ok());
        assert!(decoder.time().is_none());
        assert!(decoder.fallback_time.is_none());
        assert_eq!(decoder.station_id(), 611);
        // A second dispatch would reject this same station transition twice.
        assert!(decoder.decode_frame_at(&frame_1005(612), early).is_err());
        assert_eq!(decoder.station_id(), 0);
        assert!(decoder.fallback_time.is_none());
        decoder.set_time(early);
        assert!(decoder.decode_frame_at(&frame_1005(612), late).is_ok());
        assert_eq!(decoder.time(), Some(early));
        assert!(decoder.fallback_time.is_none());
        let mut payload = [0; 8];
        set_bitu(&mut payload, 0, 12, 1001).unwrap();
        set_bitu(&mut payload, 12, 12, 612).unwrap();
        let timed = Rtcm3Frame::from_payload(&payload).unwrap();
        assert!(decoder.decode_frame_at(&timed, early + 604_800.0).is_ok());
        assert_eq!(
            decoder.time(),
            Some(Time::from_gps_week(2400, 0.0).unwrap())
        );
        assert!(decoder.fallback_time.is_none());
    }
}
