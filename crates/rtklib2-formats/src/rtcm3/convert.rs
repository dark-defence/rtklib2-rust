// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! Stream conversion state, separate from immutable validated settings.
//!
//! The values of the constants of this module are RTKLIB-EX values, unless a doc says
//! otherwise.

use super::{
    Rtcm3Decoder, Rtcm3Encoder, Rtcm3Frame, Rtcm3Options, Rtcm3Output, Rtcm3Reader, StationInfo,
};
use crate::convert::options::InputFormat;
use crate::navmsg::NavEvent;
use crate::raw::{RawDecoder, RawEvent};
use crate::ubx::FrameReader;
use crate::ubx::decoder::UbxDecoder;
use crate::ubx::rawx::CodeChoice;
use crate::{DTTOL, Error};
use alloc::vec::Vec;
use core::fmt;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

/// The most entries of a message list.
const MAX_MESSAGES: usize = 32;
/// Milliseconds per second.
const MILLIS: f64 = 1000.0;
/// Default station cycle, milliseconds.
const STATION_PERIOD: i32 = 30_000;
/// First QZSS PRN.
const FIRST_QZSS: u8 = 193;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Observation,
    Navigation,
    Station,
}

/// Supported encoder families only.
fn family(number: u16) -> Option<Family> {
    if super::legacy_encode::message(number).is_some()
        || super::msm_encode::message(number).is_some()
    {
        Some(Family::Observation)
    } else if navigation(number).is_some() {
        Some(Family::Navigation)
    } else if matches!(number, 1005..=1008 | 1033 | 1230) {
        Some(Family::Station)
    } else {
        None
    }
}

/// The system, and the Galileo flag, of a navigation message number.
fn navigation(number: u16) -> Option<(System, bool)> {
    Some(match number {
        1019 => (System::Gps, false),
        1020 => (System::Glonass, false),
        1042 => (System::BeiDou, false),
        1044 => (System::Qzss, false),
        1045 => (System::Galileo, true),
        1046 => (System::Galileo, false),
        _ => return None,
    })
}

#[derive(Clone, Debug)]
struct Message {
    number: u16,
    family: Family,
    seconds: f64,
    millis: i32,
}

fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_ascii_whitespace())
}

/// Strict complete parse, preserving original comma ordinals and duplicate entries.
fn messages(text: &str) -> Result<Vec<Message>, Error> {
    let mut result = Vec::new();
    for (index, token) in text.split(',').enumerate() {
        let fail = |reason| Error::ConversionMessage {
            entry: index + 1,
            reason,
        };
        if index >= MAX_MESSAGES {
            return Err(fail("more than 32 entries"));
        }
        let token = trim(token);
        if token.is_empty() {
            return Err(fail("empty entry"));
        }
        let (number, seconds) = if let Some((number, period)) = token.split_once('(') {
            let period = period
                .strip_suffix(')')
                .ok_or_else(|| fail("invalid period"))?;
            let seconds = trim(period)
                .parse::<f64>()
                .map_err(|_| fail("invalid period"))?;
            (trim(number), seconds)
        } else {
            (token, 0.0)
        };
        let number = number
            .parse::<u16>()
            .map_err(|_| fail("invalid message number"))?;
        let family = family(number).ok_or_else(|| fail("unsupported message number"))?;
        if !seconds.is_finite() {
            return Err(fail("period must be finite"));
        }
        let millis = if family == Family::Station || (family == Family::Navigation && seconds > 0.0)
        {
            let value = seconds * MILLIS;
            // Truncate to a signed 32-bit integer; reject overflow before the
            // saturating cast.
            if !(value > f64::from(i32::MIN) - 1.0 && value < f64::from(i32::MAX) + 1.0) {
                return Err(fail("period milliseconds outside signed 32-bit range"));
            }
            if seconds == 0.0 {
                STATION_PERIOD
            } else {
                value as i32
            }
        } else {
            0
        };
        result.push(Message {
            number,
            family,
            seconds,
            millis,
        });
    }
    Ok(result)
}

/// Validated immutable stream conversion settings. Clone gives settings only; each
/// [`Rtcm3Converter::new`] creates fresh decoders, encoder history, ticks and cursors.
///
/// Input is UBX or RTCM 3. Message list preserves order and duplicates. Entries are
/// `number` or `number(seconds)`, separated by commas; ASCII blanks around values are
/// allowed. Empty entries and unsupported output numbers fail before conversion.
/// Both input decoders always emit all completed ephemerides, including repeats.
/// UBX accepts `-MULTICODE` and redundant `-EPHALL`; RTCM uses [`Rtcm3Options`].
///
/// `station = Some(id)` selects supplied local ID and metadata, including `Some(0)`.
/// `None` copies active RTCM ID after every frame and metadata after station messages.
/// UBX retains supplied metadata. Delta is metadata, not antenna height.
#[derive(Clone)]
pub struct Rtcm3ConvertConfig {
    input: InputFormat,
    messages: Vec<Message>,
    station: Option<u16>,
    station_info: StationInfo,
    rtcm_options: Rtcm3Options,
    code_choice: CodeChoice,
}

impl fmt::Debug for Rtcm3ConvertConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rtcm3ConvertConfig")
            .field("input", &self.input)
            .field("message_count", &self.messages.len())
            .finish_non_exhaustive()
    }
}

impl Rtcm3ConvertConfig {
    /// Compiles settings once. Errors contain fixed reasons, never caller option text.
    ///
    /// Gives [`Error::ConversionMessage`] with original one-based entry for bad list
    /// syntax, unsupported number, nonfinite period or cyclic millisecond overflow.
    /// Gives [`Error::Rtcm3`] with number 0 for invalid receiver options or station ID;
    /// requested station messages validate their writable metadata too.
    pub fn new(
        input: InputFormat,
        text: &str,
        station: Option<u16>,
        options: &str,
        station_info: StationInfo,
    ) -> Result<Self, Error> {
        let messages = messages(text)?;
        let mut rtcm_options = Rtcm3Options::default();
        match input {
            InputFormat::Ubx => {
                let words: Vec<_> = options
                    .split_ascii_whitespace()
                    .filter(|w| *w != "-EPHALL")
                    .collect();
                InputFormat::Ubx
                    .check_receiver_options(&words.join(" "))
                    .map_err(|_| receiver_error())?;
            }
            InputFormat::Rtcm3 => {
                rtcm_options = Rtcm3Options::from_options(options).map_err(|_| receiver_error())?;
            }
        }
        rtcm_options.all_ephemerides = true;
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_station_id(station.unwrap_or(0))?;
        encoder.set_station(station_info.clone());
        for message in &messages {
            if message.family == Family::Station {
                encoder.encode(message.number, false)?;
            }
        }
        Ok(Self {
            input,
            messages,
            station,
            station_info,
            rtcm_options,
            code_choice: CodeChoice::from_options(options),
        })
    }
}

fn receiver_error() -> Error {
    Error::Rtcm3 {
        number: 0,
        reason: "invalid conversion receiver options",
    }
}

/// Scalar conversion counters. Input bytes include accepted incomplete framing bytes;
/// they do not imply successful message decoding. No payload, time or position stored.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConverterStats {
    /// Bytes accepted into input framing, including prefix before an encoding error.
    pub input_bytes: u64,
    /// Complete generated RTCM frames, including a valid prefix before an error.
    pub generated_frames: u64,
    /// Serialized generated bytes, including headers and CRCs.
    pub generated_bytes: u64,
    /// Rejected frame checksums, lengths and short RTCM frames.
    pub bad_frames: u64,
    /// Complete received messages rejected by their decoder; nonfatal.
    pub bad_messages: u64,
    /// Failed encoding calls; each returned error counts once.
    pub encoding_failures: u64,
}

#[derive(Debug)]
#[allow(
    clippy::large_enum_variant,
    reason = "one input lives for the conversion; no per-frame allocation"
)]
enum Input {
    Ubx(UbxDecoder, FrameReader),
    Rtcm(Rtcm3Decoder, Rtcm3Reader),
}

#[derive(Debug)]
struct Cycle {
    tick: u32,
    satellite: Option<Satellite>,
}

/// Converts byte blocks to complete ordered RTCM frames without I/O or a clock.
///
/// Observation periods use GPST TOW and DTTOL. Positive navigation periods and all
/// station periods use wrapping signed tick differences in milliseconds. Station
/// period zero means 30 seconds; other signed periods truncate toward zero.
/// Event output precedes navigation cycles, then station cycles, once per call.
/// Explicit empty calls run cycles too. A stream server must call only on positive
/// reads: elapsed tick alone never generates output during input silence.
///
/// Keeps shared encoder slots and history across all messages and blocks. Incoming
/// phase/lock history and IODS are never copied. Output IODS starts and stays zero.
/// RTCM first timed decode lazily uses supplied GPST; later decoder time takes priority.
///
/// ```
/// use rtklib2_core::coord::EcefPosition;
/// use rtklib2_core::time::Time;
/// use rtklib2_formats::convert::options::InputFormat;
/// use rtklib2_formats::rtcm3::{Rtcm3ConvertConfig, Rtcm3Converter, StationInfo};
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let mut station = StationInfo::default();
/// station.position = EcefPosition::from_raw([1000.0, 2000.0, 3000.0]);
/// let settings = Rtcm3ConvertConfig::new(InputFormat::Ubx, "1005(1),1004,1019",
///     Some(611), "", station)?;
/// let mut converter = Rtcm3Converter::new(settings, 100);
/// let now = Time::from_gps_week(2400, 1000.0)?;
/// let mut frames = Vec::new();
/// converter.push(&[0], now, 1100, &mut frames)?;
/// assert_eq!(frames[0].number(), 1005);
/// assert_eq!(frames[0].to_bytes().len(), 25);
/// assert_eq!(converter.stats().generated_frames, 1);
/// # Ok(())
/// # }
/// ```
pub struct Rtcm3Converter {
    config: Rtcm3ConvertConfig,
    input: Input,
    encoder: Rtcm3Encoder,
    cycles: Vec<Cycle>,
    time: Option<Time>,
    stats: ConverterStats,
}

impl fmt::Debug for Rtcm3Converter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rtcm3Converter")
            .field("stats", &self.stats())
            .finish_non_exhaustive()
    }
}

impl Rtcm3Converter {
    /// Creates fresh runtime at supplied initial tick, before stream startup waits.
    pub fn new(config: Rtcm3ConvertConfig, initial_tick: u32) -> Self {
        let input = match config.input {
            InputFormat::Ubx => {
                let mut decoder = UbxDecoder::with_slot_rule(config.code_choice);
                decoder.set_all_ephemerides(true);
                Input::Ubx(decoder, FrameReader::new())
            }
            InputFormat::Rtcm3 => {
                let mut decoder = Rtcm3Decoder::new();
                decoder.set_options(config.rtcm_options);
                Input::Rtcm(decoder, Rtcm3Reader::new())
            }
        };
        let mut encoder = Rtcm3Encoder::new();
        encoder.station_id = config.station.unwrap_or(0);
        encoder.set_station(config.station_info.clone());
        let cycles = config
            .messages
            .iter()
            .map(|_| Cycle {
                tick: initial_tick,
                satellite: None,
            })
            .collect();
        Self {
            config,
            input,
            encoder,
            cycles,
            time: None,
            stats: ConverterStats::default(),
        }
    }

    /// Appends complete frames, never clearing `frames`. Malformed received frames
    /// count and decoding continues. Unavailable navigation records produce no frame.
    ///
    /// An encoding error returns [`Error::Rtcm3`]. Completed prefix remains appended;
    /// [`Self::stats`] gives exact accepted-input and generated-prefix counts. Remaining
    /// input of this call is unaccepted; stop this route after an encoding error.
    pub fn push(
        &mut self,
        bytes: &[u8],
        now_gpst: Time,
        tick: u32,
        frames: &mut Vec<Rtcm3Frame>,
    ) -> Result<(), Error> {
        let result = self.push_inner(bytes, now_gpst, tick, frames);
        if result.is_err() {
            self.stats.encoding_failures += 1;
        }
        result
    }

    /// Current scalar counts, including reader damage before an incomplete frame.
    pub fn stats(&self) -> ConverterStats {
        let mut stats = self.stats;
        match &self.input {
            Input::Ubx(decoder, reader) => {
                let input = reader.stats();
                stats.bad_frames = input.bad_checksums + input.too_long;
                stats.bad_messages = decoder.stats().bad_messages;
            }
            Input::Rtcm(_, reader) => {
                let input = reader.stats();
                stats.bad_frames = input.bad_crc + input.short_frames;
            }
        }
        stats
    }

    fn push_inner(
        &mut self,
        bytes: &[u8],
        now: Time,
        tick: u32,
        frames: &mut Vec<Rtcm3Frame>,
    ) -> Result<(), Error> {
        let mut events = Vec::new();
        for &byte in bytes {
            self.stats.input_bytes += 1;
            match &mut self.input {
                Input::Ubx(_, reader) => reader.push(&[byte]),
                Input::Rtcm(_, reader) => reader.push(&[byte]),
            }
            loop {
                match &mut self.input {
                    Input::Ubx(decoder, reader) => {
                        let Some(frame) = reader.next_frame() else {
                            break;
                        };
                        decoder.push_frame(&frame, &mut events);
                        self.time = decoder.time();
                    }
                    Input::Rtcm(decoder, reader) => {
                        let Some(frame) = reader.next_frame() else {
                            break;
                        };
                        let result = decoder.decode_frame_at(&frame, now);
                        self.time = decoder.time();
                        if self.config.station.is_none() {
                            self.encoder.station_id = decoder.station_id();
                        }
                        match result {
                            Ok(Rtcm3Output::Epoch(epoch)) => events.push(RawEvent::Epoch(epoch)),
                            Ok(Rtcm3Output::Navigation(nav)) => {
                                events.push(RawEvent::Navigation(nav))
                            }
                            Ok(Rtcm3Output::Station(station)) => {
                                events.push(RawEvent::Station(station))
                            }
                            Ok(Rtcm3Output::NoData | Rtcm3Output::Corrections(_)) => {}
                            Err(_) => self.stats.bad_messages += 1,
                        }
                    }
                }
                for event in events.drain(..) {
                    self.transfer(event, frames)?;
                }
            }
        }
        self.write_cycles(tick, Family::Navigation, frames)?;
        self.write_cycles(tick, Family::Station, frames)
    }

    /// Converts one decoded event into output frames.
    fn transfer(&mut self, event: RawEvent, frames: &mut Vec<Rtcm3Frame>) -> Result<(), Error> {
        match event {
            RawEvent::Epoch(epoch) => {
                for record in &epoch.satellites {
                    if record.satellite.system() != System::Glonass {
                        continue;
                    }
                    let channel = match &self.input {
                        Input::Ubx(decoder, _) => decoder.glonass_channel(record.satellite),
                        Input::Rtcm(decoder, _) => decoder.glonass_channel(record.satellite),
                    };
                    if let Some(channel) = channel {
                        self.encoder
                            .set_glonass_channel(record.satellite, channel)?;
                    }
                }
                if matches!(self.input, Input::Ubx(..)) {
                    self.time = Some(epoch.time);
                }
                let time = self.time.unwrap_or(epoch.time);
                self.encoder.set_conversion_observations(epoch, time)?;
                let last = self
                    .config
                    .messages
                    .iter()
                    .rposition(|message| due_observation(message, time));
                for index in 0..self.config.messages.len() {
                    if due_observation(&self.config.messages[index], time) {
                        self.emit(index, Some(index) != last, frames)?;
                    }
                }
            }
            RawEvent::Navigation(nav) => {
                match nav {
                    NavEvent::Ephemeris(eph) => {
                        if matches!(
                            eph.satellite.system(),
                            System::Gps
                                | System::Galileo
                                | System::Qzss
                                | System::BeiDou
                                | System::Navic
                        ) {
                            self.encoder.set_ephemeris(eph);
                        }
                    }
                    NavEvent::GlonassEphemeris(eph) => self.encoder.set_glonass_ephemeris(eph),
                    _ => return Ok(()),
                }
                for index in 0..self.config.messages.len() {
                    let message = &self.config.messages[index];
                    if message.family == Family::Navigation && message.seconds <= 0.0 {
                        self.emit(index, false, frames)?;
                    }
                }
            }
            RawEvent::Station(station) if self.config.station.is_none() => {
                self.encoder.set_station(station)
            }
            _ => {}
        }
        Ok(())
    }

    /// A cycle consumes its tick before search and encoding, without catch-up.
    fn write_cycles(
        &mut self,
        tick: u32,
        family: Family,
        frames: &mut Vec<Rtcm3Frame>,
    ) -> Result<(), Error> {
        for index in 0..self.config.messages.len() {
            let message = &self.config.messages[index];
            if message.family != family || (family == Family::Navigation && message.seconds <= 0.0)
            {
                continue;
            }
            if (tick.wrapping_sub(self.cycles[index].tick) as i32) < message.millis {
                continue;
            }
            self.cycles[index].tick = tick;
            if family == Family::Navigation {
                let Some(satellite) = self.next_satellite(index) else {
                    continue;
                };
                self.cycles[index].satellite = Some(satellite);
                self.encoder.ephemeris_satellite = Some(satellite);
            }
            self.emit(index, false, frames)?;
        }
        Ok(())
    }

    fn available(&self, number: u16, satellite: Satellite) -> bool {
        let Some((system, fnav)) = navigation(number) else {
            return false;
        };
        satellite.system() == system
            && if system == System::Glonass {
                self.encoder.ephemerides.glonass_of(satellite).is_some()
            } else {
                self.encoder
                    .ephemerides
                    .kepler_of(satellite, fnav)
                    .is_some()
            }
    }

    /// First minimum without availability; a later scan excludes the previous one.
    fn next_satellite(&self, index: usize) -> Option<Satellite> {
        let number = self.config.messages[index].number;
        let (system, _) = navigation(number)?;
        let first = if system == System::Qzss {
            FIRST_QZSS
        } else {
            1
        };
        let Some(previous) = self.cycles[index]
            .satellite
            .filter(|sat| sat.system() == system)
        else {
            return Satellite::new(system, first).ok();
        };
        let mut prn = previous.prn();
        loop {
            prn = prn
                .checked_add(1)
                .filter(|p| Satellite::new(system, *p).is_ok())
                .unwrap_or(first);
            if prn == previous.prn() {
                return None;
            }
            let satellite = Satellite::new(system, prn).ok()?;
            if self.available(number, satellite) {
                return Some(satellite);
            }
        }
    }

    fn emit(
        &mut self,
        index: usize,
        sync: bool,
        frames: &mut Vec<Rtcm3Frame>,
    ) -> Result<(), Error> {
        let message = &self.config.messages[index];
        if message.family == Family::Navigation
            && !self
                .encoder
                .ephemeris_satellite
                .is_some_and(|sat| self.available(message.number, sat))
        {
            return Ok(());
        }
        let output = if super::msm_encode::message(message.number).is_some() {
            self.encoder.encode_msm(message.number, sync)?
        } else {
            alloc::vec![self.encoder.encode(message.number, sync)?]
        };
        for frame in output {
            self.stats.generated_frames += 1;
            self.stats.generated_bytes += (frame.buff().len() + super::frame::CRC_LEN) as u64;
            frames.push(frame);
        }
        Ok(())
    }
}

/// True when an observation message is due at `time`.
fn due_observation(message: &Message, time: Time) -> bool {
    message.family == Family::Observation
        && (message.seconds <= 0.0
            || (time.to_gps_week().1 + DTTOL) % message.seconds <= 2.0 * DTTOL)
}
