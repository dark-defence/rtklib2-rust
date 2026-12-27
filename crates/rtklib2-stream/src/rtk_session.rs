// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! A live RTK session: rover data of a u-blox receiver and base data in RTCM 3.
//!
//! [`RtkSession`] takes the data of both receivers as they come. For each rover epoch it
//! gives the result of the RTK engine ([`Rtk`]): a [`Solution`], or the typed reason why
//! there is none. The session does no input or output itself. It has no thread and reads
//! no clock: the caller reads the ports and pushes the data.
//!
//! # Inputs
//!
//! Each side has three layers: bytes, frames and decoded events. A byte push cuts the
//! frames and calls the frame push; a frame push decodes and calls the event push. So one
//! route does the work, and data of another receiver format can come as events.
//!
//! # Events
//!
//! Each push appends [`RtkSessionEvent`] values to a list of the caller, in the order of
//! the frames. The list is not cleared.
//!
//! # Base epoch and base position
//!
//! A rover epoch uses the last complete base epoch with records that was pushed before it.
//! That epoch stays until a newer one is complete; a base epoch without records changes
//! nothing. So push the base data that are there before the rover data. The size of the
//! pieces has no effect. The engine tests the age of the pair ([`RtkOptions::max_age`], in
//! both directions); the session has no age test of its own. Without base data the engine
//! gets an empty base epoch and gives [`Error::NoBaseObservations`]. When two base epochs
//! come between two rover epochs, the slip flags of the first are not used (C uses one base
//! epoch of each read, too).
//!
//! [`BasePosition::Stream`] takes the position of messages 1005 and 1006, without the
//! antenna height. Until there is one, the engine gives [`Error::BasePositionUnknown`]. A
//! new position holds from the next rover epoch; the filter is not reset. The antenna
//! height is only shown in [`StationInfo`]; antenna values come from [`RtkOptions`]. The
//! station id has no effect on the solve.
//!
//! # Time of the base messages
//!
//! An RTCM 3 observation message holds only a part of its time. Before each rover solve
//! the session sets the time of the base decoder to the time of the rover epoch, when the
//! decoder has no time or the two differ by more than half a day.
//! [`RtkSession::set_base_time`] sets it before the first rover epoch. Observation and
//! ephemeris messages that come before any time give no data and are counted in
//! [`RtkSessionStats::base_without_time`]; a damaged message before the first time is in
//! that counter too.
//!
//! The session starts a new base decoder when it or the caller replaces a time of the
//! decoder by one that is more than half a day from it, and when
//! [`RtkSession::set_options`] changes [`NavigationSource::Rover`] to
//! [`NavigationSource::All`]. So repeated ephemeris messages are decoded again. What the
//! old decoder had collected is gone:
//!
//! * Its lock time history.
//! * Its GLONASS channels: the GLONASS phase of a message without channel data is missing
//!   until the channel comes again, for example with message 1020.
//! * The station fields: the next [`RtkSessionEvent::BaseStation`] can miss fields of other
//!   messages until they are sent again.
//! * The part of a base epoch that it had collected: the rest of that epoch comes out as an
//!   incomplete base epoch and is used.
//!
//! The base epoch, the station and the base position that the session holds stay.
//!
//! A new base decoder cannot see a loss of lock of the base from before. So the filter
//! starts again with the first base epoch of the new decoder, also that of a static
//! position: the session makes a new engine with the same options before it takes that
//! epoch over, and no phase bias from an older base epoch is kept. Until then the engine and
//! the held base epoch stay in use. Several new decoders before that epoch make one new
//! engine. Only a base frame or base bytes give such an epoch: an epoch of
//! [`RtkSession::push_base_event`] does not come from the decoder and never starts the
//! filter again. A shorter gap of the base keeps the engine. A caller that changes from
//! decoded events of a base to its frames or bytes calls [`RtkSession::clear_base`] first.
//!
//! # Navigation data
//!
//! The rover and the base records go into one store ([`NavigationSource::All`]), so equal
//! records are one record. The store and its rules are those of
//! [`session`](crate::session): see there for the SBAS records, the limits and the stop.
//! The known differences LD1 to LD4 and LD9 of that module hold here too. After a
//! [`RtkSessionEvent::Stopped`] no push changes anything; start a new session.
//!
//! Only a rover epoch moves the time of the store, so that old records can be dropped. When
//! no rover epoch comes for many hours, the records of the base alone can reach the limit
//! for a satellite, and the session stops. A first rover time that is too late does not
//! heal by itself, because the store keeps the newest time: start a new session then.
//!
//! A navigation record of the base that the store cannot take at all does not stop the
//! session: it is not stored and is counted in
//! [`RtkSessionStats::base_bad_messages`]. An RTCM 3 frame gives such a record with
//! message 1019 and a satellite field of 40 to 63 (an SBAS satellite).
//!
//! # Known differences from C
//!
//! RTKLIB-EX: the real-time server reads all its streams in one cycle, decodes the rover,
//! then the base, and then solves every rover epoch of the cycle with the same RTK step as
//! post-processing.
//!
//! * LD10 C decodes all bytes of one read of every stream first. Then each rover epoch of
//!   the read uses the first base epoch of the read. That epoch stays until a later read
//!   has a base epoch. A base epoch without records replaces it too. Here a rover epoch
//!   uses the last complete base epoch with records that was pushed before it, and the base
//!   position and navigation data that were pushed before it. With at most one base epoch
//!   in each read the pairs are the same, when the base data come first. In other cases the
//!   age and the solution can differ. The result here does not depend on the size of the
//!   pieces.
//! * LD11 C starts the RTCM decoder with the time of the computer, for a file stream with
//!   the time of the file. Here the time comes from the rover epochs or from
//!   [`RtkSession::set_base_time`], and base messages that need a time and come before it
//!   give no data and are counted. The first base epochs can be missing. A base time more
//!   than half a day away is replaced with a new decoder, and the filter starts again with
//!   the first base epoch of that decoder. The result never depends on the clock of the
//!   computer.
//! * LD12 C can take the mean of single point positions as the base position, and with
//!   antenna type `*` it takes the antenna type, delta and height of the base from the
//!   stream. Here the base position comes from messages 1005 and 1006 or from the options,
//!   and antenna values only from the options. C can also take the fixed position of the
//!   rover from the rover stream; here it comes only from the options. A base without a
//!   position message needs a fixed position. The height of message 1006 is shown and not
//!   applied.
//!
//! No test compares with C a run in which every rover epoch uses a base epoch about 1 s
//! older, as a live run with a delay of the base data does.
//!
//! # Example
//!
//! ```
//! use rtklib2_stream::rtk_session::{RtkSession, RtkSessionOptions};
//!
//! # fn main() -> Result<(), rtklib2_core::Error> {
//! let mut session = RtkSession::new(RtkSessionOptions::default())?;
//! let mut events = Vec::new();
//! // The base first: a rover epoch uses what was pushed before it.
//! session.push_base_bytes(&[], &mut events);
//! session.push_rover_bytes(&[], &mut events);
//! assert!(events.is_empty());
//! # Ok(())
//! # }
//! ```

use rtklib2_core::Error;
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::{LiveNavigationError, Navigation};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::rtk::{Rtk, RtkOptions};
use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::{Solution, Spp};
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::RawEvent;
use rtklib2_formats::rtcm3::{
    ReaderStats, Rtcm3Decoder, Rtcm3Frame, Rtcm3Output, Rtcm3Reader, StationInfo,
};
use rtklib2_formats::ubx::Frame;

use crate::rover_input::{FEED_LIMIT, NavStore, Stored, UbxInput};
use crate::session::SessionStats;

/// The largest RTCM 3 frame: 3 header bytes, 1023 payload bytes and 3 bytes of CRC (the
/// frame of [`Rtcm3Reader`]). Bytes of the base go to the reader in pieces of this size.
const BASE_FEED_LIMIT: usize = 3 + 1023 + 3;

/// The time of the base decoder is set again when it is further than this from the rover
/// (s): half a day, the limit in which the decoder completes the day of a GLONASS message
/// right. It is inside the half week of the other systems.
const BASE_TIME_LIMIT: f64 = 43_200.0;

/// Where the session takes the position of the base from.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BasePosition {
    /// From the station messages 1005 and 1006 of the base stream, without the antenna
    /// height. A position counts only when its norm is above half the radius of the earth.
    #[default]
    Stream,
    /// This position. Station messages do not change it. The value is not checked here:
    /// a position that is not set gives [`Error::BasePositionUnknown`] for each epoch.
    Fixed(EcefPosition),
}

/// Which navigation data the session uses.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavigationSource {
    /// Those of the rover and of the base.
    #[default]
    All,
    /// Those of the rover only.
    Rover,
}

/// Options of an [`RtkSession`].
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RtkSessionOptions {
    /// The options of the RTK engine.
    pub rtk: RtkOptions,
    /// Where the base position comes from.
    pub base_position: BasePosition,
    /// Which navigation data are used.
    pub navigation: NavigationSource,
}

/// One result of the session. The events come in the order of the frames.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "an event is moved once to the caller; a Box would add one allocation per epoch"
)]
pub enum RtkSessionEvent {
    /// A navigation decoder gave a new ephemeris record of this satellite.
    Ephemeris {
        /// The satellite of the record.
        satellite: Satellite,
    },
    /// New Klobuchar values of GPS replaced the old ones.
    Klobuchar,
    /// New Klobuchar values of QZSS replaced the old ones.
    QzssKlobuchar,
    /// The station data of the base changed.
    BaseStation {
        /// The station data now.
        station: StationInfo,
    },
    /// A base epoch is complete. It is used for the next rover epochs.
    BaseEpoch {
        /// The time of the base epoch.
        time: Time,
        /// The number of satellite records in it.
        satellites: usize,
    },
    /// One rover epoch: its time and the result of [`Rtk::solve`].
    Epoch {
        /// The time of the rover epoch.
        time: Time,
        /// The solution, or the reason why the epoch gives none.
        result: Result<Solution, Error>,
        /// The time of the base epoch that the engine got; `None` without base data.
        base: Option<Time>,
    },
    /// Terminal navigation failure. Start a new session to resume calculation.
    Stopped {
        /// Why calculation stopped. This is separate from ordinary solve errors.
        error: LiveNavigationError,
    },
}

/// Counters of an [`RtkSession`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RtkSessionStats {
    /// Counters of the rover input.
    pub rover: SessionStats,
    /// Counters of the reader of `push_base_bytes` (zero when only frames are pushed).
    pub base_reader: ReaderStats,
    /// Base frames that the decoder refused, and base navigation records that the store
    /// cannot take.
    pub base_bad_messages: u64,
    /// Base frames that the decoder refused while it had no time.
    pub base_without_time: u64,
}

/// A live RTK session. See the module documentation.
///
/// A clone is independent: what one of the two takes does not reach the other.
#[derive(Clone, Debug)]
pub struct RtkSession {
    options: RtkSessionOptions,
    rover: UbxInput,
    navigation: NavStore,
    /// Only tells which satellite states an epoch asks for; it never solves.
    selection: Spp,
    rtk: Rtk,
    base_reader: Rtcm3Reader,
    base_decoder: Rtcm3Decoder,
    /// The decoder was restarted and has given no base epoch yet; the first one starts the
    /// filter again.
    base_decoder_new: bool,
    /// The base epoch of the next rover epochs.
    base_epoch: Option<ObsEpoch>,
    station: Option<StationInfo>,
    /// The position of the last station message that has one.
    stream_position: Option<EcefPosition>,
    base_bad_messages: u64,
    base_without_time: u64,
}

impl RtkSession {
    /// A session with no data.
    ///
    /// # Errors
    ///
    /// The error of [`Rtk::new`] for `options.rtk`.
    pub fn new(options: RtkSessionOptions) -> Result<RtkSession, Error> {
        let rtk = Rtk::new(options.rtk.clone())?;
        Ok(RtkSession {
            selection: Spp::new(options.rtk.single_point_options()),
            rover: UbxInput::new(),
            navigation: NavStore::new(),
            rtk,
            base_reader: Rtcm3Reader::new(),
            base_decoder: Rtcm3Decoder::new(),
            base_decoder_new: false,
            base_epoch: None,
            station: None,
            stream_position: None,
            base_bad_messages: 0,
            base_without_time: 0,
            options,
        })
    }

    /// Solves the following epochs with `options`.
    ///
    /// The engine is new, so the filter starts again, also when the options are the same.
    /// The navigation data, the base epoch, the station, the bytes of the readers and the
    /// counters stay. A stopped session stays stopped.
    ///
    /// A change from [`NavigationSource::Rover`] to [`NavigationSource::All`] starts a new
    /// base decoder, with the time of the old one, and the filter starts again with the first
    /// base epoch of the new decoder (see the module documentation). Base records that are
    /// already in the store stay in use after a change from `All` to `Rover`.
    ///
    /// # Errors
    ///
    /// The error of [`Rtk::new`] for `options.rtk`; the session is then unchanged.
    pub fn set_options(&mut self, options: RtkSessionOptions) -> Result<(), Error> {
        self.rtk = Rtk::new(options.rtk.clone())?;
        self.selection = Spp::new(options.rtk.single_point_options());
        if self.options.navigation == NavigationSource::Rover
            && options.navigation == NavigationSource::All
        {
            self.restart_base_decoder(self.base_decoder.time());
        }
        self.options = options;
        Ok(())
    }

    /// Drops all of the base, for a caller that connects to another base station: the
    /// waiting bytes, the decoder, the base epoch, the station, the position from the
    /// stream and the base counters. The engine is new, because the phase biases belong to
    /// the pair of receivers. The navigation data, the rover input and the time of the base
    /// decoder stay. A stopped session stays stopped.
    pub fn clear_base(&mut self) {
        self.restart_base_decoder(self.base_decoder.time());
        // The engine is new below and no base epoch of an old decoder stays.
        self.base_decoder_new = false;
        self.base_reader = Rtcm3Reader::new();
        self.base_epoch = None;
        self.station = None;
        self.stream_position = None;
        self.base_bad_messages = 0;
        self.base_without_time = 0;
        self.restart_engine();
    }

    /// The options of the session.
    pub fn options(&self) -> &RtkSessionOptions {
        &self.options
    }

    /// Takes bytes of the rover receiver and appends the events of the frames that are
    /// complete now to `out`; `out` is not cleared. The result does not depend on how the
    /// stream is split into pieces.
    pub fn push_rover_bytes(&mut self, bytes: &[u8], out: &mut Vec<RtkSessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        for piece in bytes.chunks(FEED_LIMIT) {
            self.rover.push(piece);
            while let Some(frame) = self.rover.next_frame() {
                self.push_rover_frame(&frame, out);
                if self.stopped().is_some() {
                    return;
                }
            }
        }
    }

    /// Takes one frame of the rover receiver. For a caller that cuts the frames itself.
    pub fn push_rover_frame(&mut self, frame: &Frame, out: &mut Vec<RtkSessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        for event in self.rover.decode(frame) {
            self.push_rover_event(event, out);
        }
    }

    /// Takes one decoded result of the rover receiver, of any receiver format. An epoch is
    /// solved at once and navigation data go into the store. Every other kind is ignored.
    pub fn push_rover_event(&mut self, event: RawEvent, out: &mut Vec<RtkSessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        match event {
            RawEvent::Epoch(epoch) => self.solve_epoch(epoch, out),
            RawEvent::Navigation(event) => self.apply_nav_event(event, out),
            // `RawEvent` is `#[non_exhaustive]` and lives in another crate.
            _ => {}
        }
    }

    /// Takes bytes of the base stream (RTCM 3) and appends the events of the frames that
    /// are complete now to `out`. The result does not depend on how the stream is split
    /// into pieces.
    pub fn push_base_bytes(&mut self, bytes: &[u8], out: &mut Vec<RtkSessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        for piece in bytes.chunks(BASE_FEED_LIMIT) {
            self.base_reader.push(piece);
            while let Some(frame) = self.base_reader.next_frame() {
                self.push_base_frame(&frame, out);
                if self.stopped().is_some() {
                    return;
                }
            }
        }
    }

    /// Takes one frame of the base stream. For a caller that cuts the frames itself.
    pub fn push_base_frame(&mut self, frame: &Rtcm3Frame, out: &mut Vec<RtkSessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        let had_time = self.base_decoder.time().is_some();
        let event = match self.base_decoder.decode_frame(frame) {
            Ok(Rtcm3Output::Station(station)) => RawEvent::Station(station),
            Ok(Rtcm3Output::Epoch(epoch)) => RawEvent::Epoch(epoch),
            Ok(Rtcm3Output::Navigation(event)) => RawEvent::Navigation(event),
            // No data, also a kind that a later version adds.
            Ok(_) => return,
            Err(_) if had_time => {
                self.base_bad_messages += 1;
                return;
            }
            Err(_) => {
                self.base_without_time += 1;
                return;
            }
        };
        // Before the epoch is taken over: the biases in the engine can come from an epoch of
        // an older decoder.
        if self.base_decoder_new
            && matches!(&event, RawEvent::Epoch(epoch) if !epoch.satellites.is_empty())
        {
            self.restart_engine();
            self.base_decoder_new = false;
        }
        self.push_base_event(event, out);
    }

    /// Takes one decoded result of the base, of any receiver format. An epoch with records
    /// becomes the base epoch, a station updates the station, navigation data go into the
    /// store ([`NavigationSource::All`]). Every other kind is ignored.
    ///
    /// A navigation record that the store cannot take, for example an SBAS ephemeris of
    /// message 1019 or a value that is not finite, is not stored. It is counted in
    /// [`RtkSessionStats::base_bad_messages`] and does not stop the session.
    pub fn push_base_event(&mut self, event: RawEvent, out: &mut Vec<RtkSessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        match event {
            RawEvent::Epoch(epoch) => self.hold_base_epoch(epoch, out),
            RawEvent::Station(station) => self.update_station(station, out),
            RawEvent::Navigation(event) => match self.options.navigation {
                NavigationSource::All if NavStore::takes(&event) => {
                    self.apply_nav_event(event, out);
                }
                NavigationSource::All => self.base_bad_messages += 1,
                NavigationSource::Rover => {}
            },
            // `RawEvent` is `#[non_exhaustive]` and lives in another crate.
            _ => {}
        }
    }

    /// Sets the time of the base decoder, for a caller that knows it before the first
    /// rover epoch. The next rover epoch replaces a time that is more than half a day from
    /// it. A time more than half a day from the time of the decoder starts a new decoder,
    /// and the filter starts again with the first base epoch of the new decoder (see the
    /// module documentation).
    pub fn set_base_time(&mut self, time: Time) {
        if self.stopped().is_none() {
            self.replace_base_time(time);
        }
    }

    /// The station data of the base, `None` before the first station message.
    pub fn base_station(&self) -> Option<&StationInfo> {
        self.station.as_ref()
    }

    /// The base epoch that the next rover epoch gets.
    pub fn base_epoch(&self) -> Option<&ObsEpoch> {
        self.base_epoch.as_ref()
    }

    /// The navigation data that the session holds. It stays readable after a stop.
    pub fn navigation(&self) -> &Navigation {
        self.navigation.navigation()
    }

    /// The position of the base that the next rover epoch gets.
    pub fn base_position(&self) -> Option<EcefPosition> {
        match self.options.base_position {
            BasePosition::Fixed(position) => Some(position),
            BasePosition::Stream => self.stream_position,
        }
    }

    /// The engine, for its views of the last epoch.
    pub fn rtk(&self) -> &Rtk {
        &self.rtk
    }

    /// Terminal failure, if calculation stopped. A new session is required to resume.
    pub fn stopped(&self) -> Option<LiveNavigationError> {
        self.navigation.stopped()
    }

    /// The counters of the session.
    pub fn stats(&self) -> RtkSessionStats {
        RtkSessionStats {
            rover: self.rover.stats(),
            base_reader: self.base_reader.stats(),
            base_bad_messages: self.base_bad_messages,
            base_without_time: self.base_without_time,
        }
    }

    fn apply_nav_event(&mut self, event: NavEvent, out: &mut Vec<RtkSessionEvent>) {
        match self.navigation.store_nav_event(event) {
            Ok(Some(Stored::Ephemeris(satellite))) => {
                out.push(RtkSessionEvent::Ephemeris { satellite });
            }
            Ok(Some(Stored::Klobuchar)) => out.push(RtkSessionEvent::Klobuchar),
            Ok(Some(Stored::QzssKlobuchar)) => out.push(RtkSessionEvent::QzssKlobuchar),
            Ok(None) => {}
            Err(error) => out.push(RtkSessionEvent::Stopped { error }),
        }
    }

    fn hold_base_epoch(&mut self, epoch: ObsEpoch, out: &mut Vec<RtkSessionEvent>) {
        if epoch.satellites.is_empty() {
            return;
        }
        out.push(RtkSessionEvent::BaseEpoch {
            time: epoch.time,
            satellites: epoch.satellites.len(),
        });
        self.base_epoch = Some(epoch);
    }

    fn update_station(&mut self, station: StationInfo, out: &mut Vec<RtkSessionEvent>) {
        let position = station.position;
        let norm = position
            .as_array()
            .iter()
            .map(|v| v * v)
            .sum::<f64>()
            .sqrt();
        if norm > RE_WGS84 / 2.0 {
            self.stream_position = Some(position);
        }
        if self.station.as_ref() != Some(&station) {
            self.station = Some(station.clone());
            out.push(RtkSessionEvent::BaseStation { station });
        }
    }

    /// A new engine with the options of the session: no state of the filter stays.
    fn restart_engine(&mut self) {
        // These options made an engine before, so this gives no error.
        if let Ok(rtk) = Rtk::new(self.options.rtk.clone()) {
            self.rtk = rtk;
        }
    }

    /// Gives the base decoder `time`. A decoder with a time far from it completed its
    /// records wrong, and it gives no repeated record again: it is replaced.
    fn replace_base_time(&mut self, time: Time) {
        let far = self
            .base_decoder
            .time()
            .is_some_and(|held| (held - time).abs() > BASE_TIME_LIMIT);
        if far {
            self.restart_base_decoder(Some(time));
        } else {
            self.base_decoder.set_time(time);
        }
    }

    /// A base decoder that has decoded nothing, with `time`.
    fn restart_base_decoder(&mut self, time: Option<Time>) {
        self.base_decoder = Rtcm3Decoder::new();
        self.base_decoder_new = true;
        if let Some(time) = time {
            self.base_decoder.set_time(time);
        }
    }

    /// Before a solve: a decoder without a time, or with one far from the rover, gets the
    /// time of the rover. A near time stays, as the observation messages move it.
    fn set_decoder_time(&mut self, rover: Time) {
        let near = self
            .base_decoder
            .time()
            .is_some_and(|time| (time - rover).abs() <= BASE_TIME_LIMIT);
        if !near {
            self.replace_base_time(rover);
        }
    }

    /// Solves one rover epoch with what the session holds now.
    fn solve_epoch(&mut self, epoch: ObsEpoch, out: &mut Vec<RtkSessionEvent>) {
        self.set_decoder_time(epoch.time);
        let held = self.base_epoch.iter();
        let satellites = self
            .selection
            .state_satellites(&epoch)
            .chain(held.flat_map(|base| self.selection.state_satellites(base)));
        if let Err(error) = self.navigation.set_epoch(epoch.time, satellites) {
            out.push(RtkSessionEvent::Stopped { error });
            return;
        }
        let empty;
        let (base, base_time) = match &self.base_epoch {
            Some(base) => (base, Some(base.time)),
            None => {
                empty = ObsEpoch {
                    time: epoch.time,
                    satellites: Vec::new(),
                    code_selection: None,
                };
                (&empty, None)
            }
        };
        let position = self
            .base_position()
            .unwrap_or_else(|| EcefPosition::from_raw([0.0; 3]));
        let result = self
            .rtk
            .solve(&epoch, base, &position, self.navigation.navigation());
        out.push(RtkSessionEvent::Epoch {
            time: epoch.time,
            result,
            base: base_time,
        });
    }
}
