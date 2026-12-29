// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The messages of state space corrections (SSR): the RTCM numbers 1057 to 1068, 1240
//! to 1270, and the same content in message 4076 of the IGS.
//!
//! A message gives a [`SsrMessage`]. The decoder keeps only its time: the corrections
//! live in the [`Corrections`] store of the caller. The field widths and scales are
//! RTKLIB-EX values.

use super::decoder::{Rtcm3Decoder, Rtcm3Output};
use super::frame::{BODY_POS, Rtcm3Frame, length_error};
use crate::Error;
use crate::navmsg::bits::{get_bits, get_bitu};
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use rtklib2_core::corrections::{
    ClockCorrection, CodeBiases, CorrectionPart, Corrections, HighRateClock, IonosphereCorrection,
    OrbitCorrection, PhaseBiases, RangeAccuracy, Validity,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use vtec::TYPE_1264;

mod signals;
#[cfg(test)]
mod tests;
mod vtec;

/// The update intervals (s) of the 16 values of the interval field.
const UPDATE_INTERVALS: [f64; 16] = [
    1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 240.0, 300.0, 600.0, 900.0, 1800.0, 3600.0,
    7200.0, 10800.0,
];

/// Width of the epoch time of GLONASS in an RTCM message: the time of day (s).
const DAY_EPOCH_BITS: usize = 17;
/// Width of the epoch time of all others: the time of week (s).
const WEEK_EPOCH_BITS: usize = 20;
/// Widths of the version and of the subtype of message 4076.
const VERSION_BITS: usize = 3;
const SUBTYPE_BITS: usize = 8;
/// Widths of the head fields.
const INTERVAL_BITS: usize = 4;
const ISSUE_BITS: usize = 4;
const PROVIDER_BITS: usize = 16;
const SOLUTION_BITS: usize = 4;
const COUNT_BITS: usize = 6;
/// Width of the satellite count of QZSS in an RTCM message.
const QZSS_COUNT_BITS: usize = 4;
/// Widths of the signal count, of a signal number and of a code bias.
const SIGNAL_COUNT_BITS: usize = 5;
const SIGNAL_BITS: usize = 5;
const CODE_BIAS_BITS: usize = 14;
/// Step of a code bias (m).
const CODE_BIAS_STEP: f64 = 0.01;
/// Widths of the accuracy index and of the high-rate clock, and the step of the latter (m).
const ACCURACY_BITS: usize = 6;
const HIGH_RATE_BITS: usize = 22;
const HIGH_RATE_STEP: f64 = 1e-4;
/// Width of the two consistency indicators of a phase bias head.
const INDICATOR_BITS: usize = 2;
/// Widths of the yaw angle and of its rate.
const YAW_BITS: usize = 9;
const YAW_RATE_BITS: usize = 8;
/// Steps of half a turn of the yaw angle and of its rate, and half a turn (degrees).
const YAW_STEPS: f64 = 256.0;
const YAW_RATE_STEPS: f64 = 8192.0;
const HALF_TURN: f64 = 180.0;
/// Width of the integer indicators and of the discontinuity counter of a signal, which
/// are not read.
const INTEGER_BITS: usize = 1 + 2 + 4;
/// Width of a phase bias and its step (m).
const PHASE_BIAS_BITS: usize = 20;
const PHASE_BIAS_STEP: f64 = 1e-4;
/// Bits of a phase bias signal.
const PHASE_SIGNAL_BITS: usize = SIGNAL_BITS + INTEGER_BITS + PHASE_BIAS_BITS;

/// Widths and steps of the radial, along-track and cross-track offsets (m).
const OFFSET_FIELDS: [(usize, f64); 3] = [(22, 1e-4), (20, 4e-4), (20, 4e-4)];
/// Widths and steps of the rates of the offsets (m/s).
const RATE_FIELDS: [(usize, f64); 3] = [(21, 1e-6), (19, 4e-6), (19, 4e-6)];
/// Widths and steps of the clock polynomial (m, m/s, m/s^2).
const CLOCK_FIELDS: [(usize, f64); 3] = [(22, 1e-4), (21, 1e-6), (27, 2e-8)];

/// Number added to the satellite number of a message: QZSS, SBAS in an RTCM message and
/// SBAS in message 4076.
const QZSS_OFFSET: u32 = 192;
const SBAS_OFFSET: u32 = 120;
const IGS_SBAS_OFFSET: u32 = 119;

/// The RTCM numbers of the kinds orbit to high-rate clock start here for each system.
const RTCM_BLOCKS: [(u16, System); 6] = [
    (1057, System::Gps),
    (1063, System::Glonass),
    (1240, System::Galileo),
    (1246, System::Qzss),
    (1252, System::Sbas),
    (1258, System::BeiDou),
];
/// The kinds of a block of RTCM numbers, in the order of the numbers.
const RTCM_KINDS: [Kind; 6] = [
    Kind::Orbit,
    Kind::Clock,
    Kind::CodeBias,
    Kind::Combined,
    Kind::Accuracy,
    Kind::HighRate,
];

/// The RTCM numbers of the phase biases start here, one for each system of the list.
const PHASE_FIRST: u16 = 1265;
const PHASE_SYSTEMS: [System; 6] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::Sbas,
    System::BeiDou,
];

/// The message of the IGS.
pub(super) const TYPE_4076: u16 = 4076;
/// The subtype of message 4076 with the content of message 1264.
const IGS_VTEC: u8 = 201;
/// The subtypes of message 4076 of each system start here.
const IGS_BLOCKS: [(u8, System); 6] = [
    (21, System::Gps),
    (41, System::Glonass),
    (61, System::Galileo),
    (81, System::Qzss),
    (101, System::BeiDou),
    (121, System::Sbas),
];
/// The kinds of a block of subtypes, in the order of the subtypes.
const IGS_KINDS: [Kind; 7] = [
    Kind::Orbit,
    Kind::Clock,
    Kind::Combined,
    Kind::HighRate,
    Kind::CodeBias,
    Kind::PhaseBias,
    Kind::Accuracy,
];

/// What the records of a message hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Orbit,
    Clock,
    CodeBias,
    Combined,
    Accuracy,
    HighRate,
    PhaseBias,
}

/// The layout of a message with records of satellites.
#[derive(Clone, Copy, Debug)]
struct Layout {
    number: u16,
    system: System,
    kind: Kind,
    /// The subtype in message 4076, `None` for an RTCM number.
    igs: Option<u8>,
}

/// One message of state space corrections.
///
/// ```
/// use rtklib2_core::corrections::Corrections;
/// use rtklib2_core::sat::{Satellite, System};
/// use rtklib2_core::time::Time;
/// use rtklib2_formats::raw::{RawDecoder, RawEvent};
/// use rtklib2_formats::rtcm3::Rtcm3Decoder;
///
/// // One frame of message 1058: the clock correction of G05.
/// let bytes = [
///     0xD3, 0x00, 0x12, 0x42, 0x22, 0xAA, 0x08, 0x20, 0x80, 0x00, 0x00, 0x22, 0x80, 0x27,
///     0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x4B, 0x3C, 0xDE,
/// ];
/// let mut decoder = Rtcm3Decoder::new();
/// decoder.set_time(Time::from_gps_week(2442, 174_600.0)?);
/// let mut events = Vec::new();
/// decoder.push_bytes(&bytes, &mut events);
/// let mut store = Corrections::default();
/// for event in &events {
///     if let RawEvent::Corrections(message) = event {
///         message.apply(&mut store);
///     }
/// }
/// let satellite = Satellite::new(System::Gps, 5)?;
/// let clock = store.satellite(satellite).and_then(|entry| entry.clock.as_ref());
/// assert_eq!(clock.map(|clock| clock.polynomial), Some([0.5, 0.0, 0.0]));
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
///
/// Known differences from RTKLIB-EX:
///
/// - KD-RS1: all biases of a phase bias message with an RTCM number are read. RTKLIB-EX
///   asks for 49 bits for a bias of 32 bits, so the last bias of the last satellite is
///   lost.
/// - KD-RS2: each layer keeps its coefficients. RTKLIB-EX clears those of all layers for
///   each layer, so only the last one stays.
/// - KD-RS3: a message that is too short for its head or its layers is refused and does
///   not move the time. RTKLIB-EX reads bytes of an earlier message.
/// - KD-RS4: a layer of degree or order 16 keeps its values. RTKLIB-EX writes past its
///   arrays of 16.
/// - KD-RS5: message 4076 with the subtype 201, the VTEC message of the IGS, is read.
///   RTKLIB-EX reports it as unsupported.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SsrMessage {
    /// The message number.
    pub number: u16,
    /// The subtype of message 4076, `None` for an RTCM number.
    pub igs_subtype: Option<u8>,
    /// GPS time of the epoch of the corrections. The decoder takes it as its time.
    pub time: Time,
    /// More messages of the same epoch follow.
    pub more_follows: bool,
    /// Number of the provider.
    pub provider: u16,
    /// Number of the solution of the provider.
    pub solution: u8,
    /// The corrections of each satellite, in the order of the message. A combined message
    /// gives an orbit part and a clock part for each satellite.
    pub parts: Vec<(Satellite, CorrectionPart)>,
    /// The ionosphere correction of the message.
    pub ionosphere: Option<IonosphereCorrection>,
    /// RTKLIB-EX returns this message as data: not one with more to follow, unless it is
    /// a phase bias or a VTEC message.
    data: bool,
}

impl SsrMessage {
    /// Puts all corrections of the message into the store.
    pub fn apply(&self, store: &mut Corrections) {
        for (satellite, part) in &self.parts {
            store.apply(*satellite, part.clone());
        }
        if let Some(ionosphere) = &self.ionosphere {
            store.ionosphere = Some(ionosphere.clone());
        }
    }

    /// Whether RTKLIB-EX returns this message as data. It returns 0 for some with more
    /// to follow, and then a converter does not take the time of the decoder.
    pub(crate) fn is_data(&self) -> bool {
        self.data
    }
}

/// The bits of a frame, read in order.
#[derive(Clone, Copy)]
struct Fields<'a> {
    buff: &'a [u8],
    pos: usize,
    end: usize,
    number: u16,
}

impl Fields<'_> {
    fn new(frame: &Rtcm3Frame) -> Fields<'_> {
        Fields {
            buff: frame.buff(),
            pos: BODY_POS,
            end: frame.bit_len(),
            number: frame.number(),
        }
    }

    /// Whether the frame has `len` more bits.
    fn has(&self, len: usize) -> bool {
        self.pos + len <= self.end
    }

    fn unsigned(&mut self, len: usize) -> Result<u32, Error> {
        let value = get_bitu(self.buff, self.pos, len).ok_or_else(|| length_error(self.number))?;
        self.pos += len;
        Ok(value)
    }

    fn signed(&mut self, len: usize) -> Result<i32, Error> {
        let value = get_bits(self.buff, self.pos, len).ok_or_else(|| length_error(self.number))?;
        self.pos += len;
        Ok(value)
    }

    /// Signed fields, each as its count of steps.
    fn scaled(&mut self, fields: [(usize, f64); 3]) -> Result<[f64; 3], Error> {
        let mut values = [0.0; 3];
        for (value, (len, step)) in values.iter_mut().zip(fields) {
            *value = f64::from(self.signed(len)?) * step;
        }
        Ok(values)
    }
}

/// The head of a message with records.
struct Head {
    validity: Validity,
    more_follows: bool,
    regional_datum: bool,
    provider: u16,
    solution: u8,
    count: u32,
}

impl Layout {
    /// The layout of an RTCM number.
    fn of_number(number: u16) -> Option<Layout> {
        let block = RTCM_BLOCKS.iter().find_map(|&(first, system)| {
            let kind = RTCM_KINDS.get(usize::from(number.checked_sub(first)?))?;
            Some((system, *kind))
        });
        let (system, kind) = block.or_else(|| {
            let system = PHASE_SYSTEMS.get(usize::from(number.checked_sub(PHASE_FIRST)?))?;
            Some((*system, Kind::PhaseBias))
        })?;
        Some(Layout {
            number,
            system,
            kind,
            igs: None,
        })
    }

    /// The layout of a subtype of message 4076.
    fn of_subtype(subtype: u8) -> Option<Layout> {
        let (system, kind) = IGS_BLOCKS.iter().find_map(|&(first, system)| {
            let kind = IGS_KINDS.get(usize::from(subtype.checked_sub(first)?))?;
            Some((system, *kind))
        })?;
        Some(Layout {
            number: TYPE_4076,
            system,
            kind,
            igs: Some(subtype),
        })
    }

    /// Whether the head has the datum flag.
    fn has_datum(self) -> bool {
        matches!(self.kind, Kind::Orbit | Kind::Combined)
    }

    /// Whether the epoch is the GLONASS time of day.
    fn day_epoch(self) -> bool {
        self.igs.is_none() && self.system == System::Glonass
    }

    fn count_bits(self) -> usize {
        if self.igs.is_none() && self.system == System::Qzss {
            QZSS_COUNT_BITS
        } else {
            COUNT_BITS
        }
    }

    /// Bits of the head after the message number, or after the subtype of message 4076.
    fn head_bits(self) -> usize {
        let epoch = if self.day_epoch() {
            DAY_EPOCH_BITS
        } else {
            WEEK_EPOCH_BITS
        };
        epoch
            + INTERVAL_BITS
            + 1
            + usize::from(self.has_datum())
            + ISSUE_BITS
            + PROVIDER_BITS
            + SOLUTION_BITS
            + if self.kind == Kind::PhaseBias {
                INDICATOR_BITS
            } else {
                0
            }
            + self.count_bits()
    }

    /// Bits of the satellite number of a record.
    fn satellite_bits(self) -> usize {
        match self.system {
            _ if self.igs.is_some() => 6,
            System::Glonass => 5,
            System::Qzss => 4,
            _ => 6,
        }
    }

    /// Bits of the issue of the ephemeris and of its check value.
    fn issue_bits(self) -> (usize, usize) {
        match self.system {
            _ if self.igs.is_some() => (8, 0),
            System::Galileo => (10, 0),
            System::BeiDou => (10, 8),
            System::Sbas => (9, 24),
            _ => (8, 0),
        }
    }

    /// The codes of the signal numbers of the bias messages.
    fn signals(self) -> &'static [Option<Code>] {
        match (self.igs, self.system) {
            (None, System::Gps) => signals::RTCM_GPS,
            (None, System::Glonass) => signals::RTCM_GLONASS,
            (None, System::Galileo) => signals::RTCM_GALILEO,
            (None, System::Qzss) => signals::RTCM_QZSS,
            (None, System::BeiDou) => signals::RTCM_BEIDOU,
            (None, System::Sbas) => signals::RTCM_SBAS,
            (Some(_), System::Gps) => signals::IGS_GPS,
            (Some(_), System::Glonass) => signals::IGS_GLONASS,
            (Some(_), System::Galileo) => signals::IGS_GALILEO,
            (Some(_), System::Qzss) => signals::IGS_QZSS,
            (Some(_), System::BeiDou) => signals::IGS_BEIDOU,
            (Some(_), System::Sbas) => signals::IGS_SBAS,
            // No message has NavIC.
            _ => &[],
        }
    }

    /// The satellite of a number in a record, `None` when there is no such satellite.
    fn satellite(self, number: u32) -> Option<Satellite> {
        let offset = match self.system {
            System::Qzss => QZSS_OFFSET,
            System::Sbas if self.igs.is_some() => IGS_SBAS_OFFSET,
            System::Sbas => SBAS_OFFSET,
            _ => 0,
        };
        let prn = u8::try_from(number + offset).ok()?;
        Satellite::new(self.system, prn).ok()
    }
}

impl Rtcm3Decoder {
    /// Decodes a message of state space corrections.
    pub(super) fn decode_ssr(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        let mut fields = Fields::new(frame);
        let mut subtype = None;
        let layout = if frame.number() == TYPE_4076 {
            // The version is not looked at.
            if !fields.has(VERSION_BITS + SUBTYPE_BITS + 1) {
                return Err(length_error(TYPE_4076));
            }
            fields.unsigned(VERSION_BITS)?;
            let value = fields.unsigned(SUBTYPE_BITS)? as u8;
            subtype = Some(value);
            Layout::of_subtype(value)
        } else {
            Layout::of_number(frame.number())
        };
        if frame.number() == TYPE_1264 || subtype == Some(IGS_VTEC) {
            return self.decode_vtec(fields, subtype);
        }
        match layout {
            Some(layout) => self.decode_records(layout, fields),
            None => Ok(Rtcm3Output::NoData),
        }
    }

    /// The head of a message. A frame that is too short for it leaves the time unchanged.
    fn ssr_head(&mut self, layout: Layout, fields: &mut Fields<'_>) -> Result<Head, Error> {
        if !fields.has(layout.head_bits()) {
            return Err(length_error(layout.number));
        }
        let time = if layout.day_epoch() {
            let tod = fields.unsigned(DAY_EPOCH_BITS)?;
            self.adjday_glot(f64::from(tod), layout.number)?
        } else {
            let tow = fields.unsigned(WEEK_EPOCH_BITS)?;
            self.adjweek(f64::from(tow), layout.number)?
        };
        let interval = UPDATE_INTERVALS[fields.unsigned(INTERVAL_BITS)? as usize];
        let more_follows = fields.unsigned(1)? == 1;
        // The datum flag is before the issue in an RTCM message and after the solution
        // number in message 4076.
        let datum = layout.has_datum();
        let mut regional_datum = datum && layout.igs.is_none() && fields.unsigned(1)? == 1;
        let issue = fields.unsigned(ISSUE_BITS)? as u8;
        let provider = fields.unsigned(PROVIDER_BITS)? as u16;
        let solution = fields.unsigned(SOLUTION_BITS)? as u8;
        if datum && layout.igs.is_some() {
            regional_datum = fields.unsigned(1)? == 1;
        }
        if layout.kind == Kind::PhaseBias {
            fields.unsigned(INDICATOR_BITS)?;
        }
        let count = fields.unsigned(layout.count_bits())?;
        Ok(Head {
            validity: Validity::new(time, interval, issue),
            more_follows,
            regional_datum,
            provider,
            solution,
            count,
        })
    }

    /// Reads the head and then the records that fit into the frame.
    fn decode_records(
        &mut self,
        layout: Layout,
        mut fields: Fields<'_>,
    ) -> Result<Rtcm3Output, Error> {
        let head = self.ssr_head(layout, &mut fields)?;
        let mut parts = Vec::new();
        match layout.kind {
            Kind::CodeBias => code_bias_records(layout, &head, &mut fields, &mut parts)?,
            Kind::PhaseBias => phase_bias_records(layout, &head, &mut fields, &mut parts)?,
            Kind::Accuracy | Kind::HighRate => {
                single_value_records(layout, &head, &mut fields, &mut parts)?;
            }
            _ => orbit_clock_records(layout, &head, &mut fields, &mut parts)?,
        }
        Ok(Rtcm3Output::Corrections(SsrMessage {
            number: layout.number,
            igs_subtype: layout.igs,
            time: head.validity.time,
            more_follows: head.more_follows,
            provider: head.provider,
            solution: head.solution,
            parts,
            ionosphere: None,
            data: layout.kind == Kind::PhaseBias || !head.more_follows,
        }))
    }
}

/// Reads orbit, clock or combined records. A record that does not fit ends the message; a
/// record of an unknown satellite is left out.
fn orbit_clock_records(
    layout: Layout,
    head: &Head,
    fields: &mut Fields<'_>,
    parts: &mut Vec<(Satellite, CorrectionPart)>,
) -> Result<(), Error> {
    let orbit = matches!(layout.kind, Kind::Orbit | Kind::Combined);
    let clock = matches!(layout.kind, Kind::Clock | Kind::Combined);
    let (issue_bits, check_bits) = layout.issue_bits();
    let mut len = layout.satellite_bits();
    if orbit {
        let widths = OFFSET_FIELDS.iter().chain(&RATE_FIELDS);
        len += issue_bits + check_bits + widths.map(|(len, _)| len).sum::<usize>();
    }
    if clock {
        len += CLOCK_FIELDS.iter().map(|(len, _)| len).sum::<usize>();
    }
    for _ in 0..head.count {
        if !fields.has(len) {
            break;
        }
        let number = fields.unsigned(layout.satellite_bits())?;
        let orbit_part = if orbit {
            let mut issue = fields.unsigned(issue_bits)?;
            let check = fields.unsigned(check_bits)?;
            // BeiDou in an RTCM message: the issue is the second field.
            if layout.system == System::BeiDou && layout.igs.is_none() {
                issue = check;
            }
            let offset = fields.scaled(OFFSET_FIELDS)?;
            let rate = fields.scaled(RATE_FIELDS)?;
            let mut value = OrbitCorrection::new(head.validity, issue as i32, offset, rate);
            value.ephemeris_crc = check;
            value.regional_datum = head.regional_datum;
            Some(CorrectionPart::Orbit(value))
        } else {
            None
        };
        let clock_part = if clock {
            let polynomial = fields.scaled(CLOCK_FIELDS)?;
            let value = ClockCorrection::new(head.validity, polynomial);
            Some(CorrectionPart::Clock(value))
        } else {
            None
        };
        if let Some(satellite) = layout.satellite(number) {
            parts.extend(orbit_part.map(|part| (satellite, part)));
            parts.extend(clock_part.map(|part| (satellite, part)));
        }
    }
    Ok(())
}

/// Reads code bias records. A signal that does not fit ends the record of its satellite,
/// a satellite that does not fit ends the message. An unknown signal or satellite is
/// left out. Of a signal that is there twice, the last value stays.
fn code_bias_records(
    layout: Layout,
    head: &Head,
    fields: &mut Fields<'_>,
    parts: &mut Vec<(Satellite, CorrectionPart)>,
) -> Result<(), Error> {
    for _ in 0..head.count {
        if !fields.has(layout.satellite_bits() + SIGNAL_COUNT_BITS) {
            break;
        }
        let number = fields.unsigned(layout.satellite_bits())?;
        let count = fields.unsigned(SIGNAL_COUNT_BITS)?;
        let mut values = BTreeMap::new();
        for _ in 0..count {
            if !fields.has(SIGNAL_BITS + CODE_BIAS_BITS) {
                break;
            }
            let signal = fields.unsigned(SIGNAL_BITS)? as usize;
            let value = f64::from(fields.signed(CODE_BIAS_BITS)?) * CODE_BIAS_STEP;
            if let Some(&Some(code)) = layout.signals().get(signal) {
                values.insert(code, value);
            }
        }
        if let Some(satellite) = layout.satellite(number) {
            let values = values.into_iter().collect();
            let part = CorrectionPart::CodeBiases(CodeBiases::new(head.validity, values));
            parts.push((satellite, part));
        }
    }
    Ok(())
}

/// Reads accuracy or high-rate clock records: one value for each satellite.
fn single_value_records(
    layout: Layout,
    head: &Head,
    fields: &mut Fields<'_>,
    parts: &mut Vec<(Satellite, CorrectionPart)>,
) -> Result<(), Error> {
    let accuracy = layout.kind == Kind::Accuracy;
    let width = if accuracy {
        ACCURACY_BITS
    } else {
        HIGH_RATE_BITS
    };
    for _ in 0..head.count {
        if !fields.has(layout.satellite_bits() + width) {
            break;
        }
        let number = fields.unsigned(layout.satellite_bits())?;
        let part = if accuracy {
            let index = fields.unsigned(width)? as u8;
            CorrectionPart::Accuracy(RangeAccuracy::new(head.validity, index))
        } else {
            let offset = f64::from(fields.signed(width)?) * HIGH_RATE_STEP;
            CorrectionPart::HighRateClock(HighRateClock::new(head.validity, offset))
        };
        if let Some(satellite) = layout.satellite(number) {
            parts.push((satellite, part));
        }
    }
    Ok(())
}

/// Reads phase bias records, as code bias records. Each record has a yaw angle and its
/// rate before the signals.
fn phase_bias_records(
    layout: Layout,
    head: &Head,
    fields: &mut Fields<'_>,
    parts: &mut Vec<(Satellite, CorrectionPart)>,
) -> Result<(), Error> {
    let record = layout.satellite_bits() + SIGNAL_COUNT_BITS + YAW_BITS + YAW_RATE_BITS;
    for _ in 0..head.count {
        if !fields.has(record) {
            break;
        }
        let number = fields.unsigned(layout.satellite_bits())?;
        let count = fields.unsigned(SIGNAL_COUNT_BITS)?;
        let yaw = f64::from(fields.unsigned(YAW_BITS)?) / YAW_STEPS * HALF_TURN;
        let yaw_rate = f64::from(fields.signed(YAW_RATE_BITS)?) / YAW_RATE_STEPS * HALF_TURN;
        let mut values = BTreeMap::new();
        for _ in 0..count {
            if !fields.has(PHASE_SIGNAL_BITS) {
                break;
            }
            let signal = fields.unsigned(SIGNAL_BITS)? as usize;
            fields.unsigned(INTEGER_BITS)?;
            let value = f64::from(fields.signed(PHASE_BIAS_BITS)?) * PHASE_BIAS_STEP;
            if let Some(&Some(code)) = layout.signals().get(signal) {
                values.insert(code, value);
            }
        }
        if let Some(satellite) = layout.satellite(number) {
            let values = values.into_iter().collect();
            let mut biases = PhaseBiases::new(head.validity, values);
            biases.yaw_angle = yaw.to_radians();
            biases.yaw_rate = yaw_rate.to_radians();
            parts.push((satellite, CorrectionPart::PhaseBiases(biases)));
        }
    }
    Ok(())
}
