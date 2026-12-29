// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The messages of state space corrections (SSR): the RTCM numbers 1057 to 1068 and 1240
//! to 1263, and the same content in message 4076 of the IGS.
//!
//! A message gives a [`SsrMessage`]. The decoder keeps only its time: the corrections
//! live in the [`Corrections`] store of the caller. The field widths and scales are
//! RTKLIB-EX values.

use super::decoder::{Rtcm3Decoder, Rtcm3Output};
use super::frame::{BODY_POS, Rtcm3Frame, length_error};
use crate::Error;
use crate::navmsg::bits::get_bitu;
use alloc::vec::Vec;
use rtklib2_core::corrections::{CorrectionPart, Corrections, IonosphereCorrection, Validity};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

#[cfg(test)]
mod tests;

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

/// The message of the IGS.
pub(super) const TYPE_4076: u16 = 4076;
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

    /// Whether RTKLIB-EX returns this message as data. It returns 0 for one with more
    /// to follow, and then a converter does not take the time of the decoder.
    pub(crate) fn is_data(&self) -> bool {
        !self.more_follows
    }
}

/// The bits of a frame, read in order.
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
}

/// The head of a message with records.
struct Head {
    validity: Validity,
    more_follows: bool,
    provider: u16,
    solution: u8,
}

impl Layout {
    /// The layout of an RTCM number.
    fn of_number(number: u16) -> Option<Layout> {
        let (system, kind) = RTCM_BLOCKS.iter().find_map(|&(first, system)| {
            let kind = RTCM_KINDS.get(usize::from(number.checked_sub(first)?))?;
            Some((system, *kind))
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
            + self.count_bits()
    }
}

impl Rtcm3Decoder {
    /// Decodes a message of state space corrections.
    pub(super) fn decode_ssr(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        let mut fields = Fields::new(frame);
        let layout = if frame.number() == TYPE_4076 {
            // The version is not looked at.
            if !fields.has(VERSION_BITS + SUBTYPE_BITS + 1) {
                return Err(length_error(TYPE_4076));
            }
            fields.unsigned(VERSION_BITS)?;
            Layout::of_subtype(fields.unsigned(SUBTYPE_BITS)? as u8)
        } else {
            Layout::of_number(frame.number())
        };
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
        if datum && layout.igs.is_none() {
            fields.unsigned(1)?;
        }
        let issue = fields.unsigned(ISSUE_BITS)? as u8;
        let provider = fields.unsigned(PROVIDER_BITS)? as u16;
        let solution = fields.unsigned(SOLUTION_BITS)? as u8;
        if datum && layout.igs.is_some() {
            fields.unsigned(1)?;
        }
        Ok(Head {
            validity: Validity::new(time, interval, issue),
            more_follows,
            provider,
            solution,
        })
    }

    /// Reads the head and then the records that fit into the frame.
    fn decode_records(
        &mut self,
        layout: Layout,
        mut fields: Fields<'_>,
    ) -> Result<Rtcm3Output, Error> {
        if matches!(
            layout.kind,
            Kind::CodeBias | Kind::Accuracy | Kind::HighRate | Kind::PhaseBias
        ) {
            return Ok(Rtcm3Output::NoData);
        }
        let head = self.ssr_head(layout, &mut fields)?;
        Ok(Rtcm3Output::Corrections(SsrMessage {
            number: layout.number,
            igs_subtype: layout.igs,
            time: head.validity.time,
            more_follows: head.more_follows,
            provider: head.provider,
            solution: head.solution,
            parts: Vec::new(),
            ionosphere: None,
        }))
    }
}
