// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The station data of RTCM 3: the types 1005, 1006, 1007, 1008, 1033 and 1230.
//!
//! The decoders port `decode_type1005` (`src/rtcm3.c:460-496`), `decode_type1006`
//! (498-535), `decode_type1007` (537-568), `decode_type1008` (570-605), `decode_type1033`
//! (1065-1120) and `decode_type1230` (2617-2648). They write the data into the station of
//! the decoder as C writes `rtcm->sta` (`sta_t`, `src/rtklib.h:900-919`).

use super::decoder::Rtcm3Decoder;
use super::frame::{BODY_POS, Rtcm3Frame, length_error};
use crate::Error;
use crate::navmsg::bits::{get_bits, get_bits_38, get_bitu};
use crate::ubx::mon::text;
use rtklib2_core::coord::EcefPosition;

/// Width of the station id (`src/rtcm3.c:467`).
pub(super) const STATION_ID_BITS: usize = 12;

/// Width of the ITRF year (`src/rtcm3.c:468`).
pub(super) const ITRF_BITS: usize = 6;

/// Bits after the ITRF year that C skips: the system indicators and the station indicator
/// (`i+= 6+4`, `src/rtcm3.c:468`).
const ITRF_GAP_BITS: usize = 4;

/// Width of a coordinate (`getbits_38`, `src/rtcm3.c:455-458`).
const COORD_BITS: usize = 38;

/// Bits after a coordinate that C skips (`i+=38+2`, `src/rtcm3.c:469`).
const COORD_GAP_BITS: usize = 2;

/// Width of the antenna height (`src/rtcm3.c:510`).
pub(super) const ANT_HEIGHT_BITS: usize = 16;

/// Bits of a 1005 body after the number: the exact size (`i+140==rtcm->len*8`,
/// `src/rtcm3.c:466`).
const BODY_1005_BITS: usize = 140;

/// Bits of a 1006 body after the number: the smallest size (`i+156<=rtcm->len*8`,
/// `src/rtcm3.c:504`).
const BODY_1006_BITS: usize = 156;

/// Step of a coordinate and of the antenna height in m (`rr[j]*0.0001`,
/// `src/rtcm3.c:490`, `532`).
pub(super) const POSITION_STEP: f64 = 0.0001;

/// The reason of an error for a message of another station (`test_staid` returns 0).
const REASON_STATION: &str = "station id invalid";

/// Message numbers of the station messages.
pub(super) const TYPE_1005: u16 = 1005;
pub(super) const TYPE_1006: u16 = 1006;
pub(super) const TYPE_1007: u16 = 1007;
pub(super) const TYPE_1008: u16 = 1008;
pub(super) const TYPE_1033: u16 = 1033;
pub(super) const TYPE_1230: u16 = 1230;

/// Width of a text count (`getbitu(rtcm->buff,i+12,8)`, `src/rtcm3.c:543`).
pub(super) const COUNT_BITS: usize = 8;

/// Width of an antenna setup id (`src/rtcm3.c:550`).
pub(super) const SETUP_BITS: usize = 8;

/// Width of a text character (`src/rtcm3.c:548`).
pub(super) const CHAR_BITS: usize = 8;

/// Most characters that C reads into a text (`j<n&&j<31`, `src/rtcm3.c:547`); the C buffer
/// `des[32]` holds them and the end mark.
pub(super) const MAX_TEXT: usize = 31;

/// Number of texts of 1033 and size of the arrays of counts and texts: the antenna
/// descriptor, the antenna serial number, the receiver type, the receiver version and
/// the receiver serial number, in the order of the message (`src/rtcm3.c:1071-1075`).
const TEXT_COUNT: usize = 5;

/// Width of the GLONASS code-phase alignment flag (`src/rtcm3.c:2626`).
pub(super) const ALIGN_BITS: usize = 1;

/// Bits after the alignment flag that C skips (`i+= 1+3`, `src/rtcm3.c:2626`).
pub(super) const ALIGN_GAP_BITS: usize = 3;

/// Width of the bias mask of 1230 (`src/rtcm3.c:2627`).
pub(super) const MASK_BITS: usize = 4;

/// Width of a GLONASS code-phase bias (`src/rtcm3.c:2642`).
pub(super) const BIAS_BITS: usize = 16;

/// Number of GLONASS code-phase biases (`j<4`, `src/rtcm3.c:2640`).
pub(super) const BIAS_COUNT: usize = 4;

/// Value of a bias that means "invalid" (`bias!=-32768`, `src/rtcm3.c:2643`).
pub(super) const BIAS_INVALID: i32 = -32768;

/// Step of a GLONASS code-phase bias in m (`bias*0.02`, `src/rtcm3.c:2644`).
pub(super) const BIAS_STEP: f64 = 0.02;

/// Bits of 1230 up to the mask: the message is too short when `i+20>=rtcm->len*8`
/// (`src/rtcm3.c:2621`).
const BODY_1230_MIN_BITS: usize = 20;

/// The unsigned field `pos`, `len` of the frame; a length error when it is not inside.
fn field(buff: &[u8], pos: usize, len: usize, number: u16) -> Result<u32, Error> {
    get_bitu(buff, pos, len).ok_or_else(|| length_error(number))
}

/// The 38-bit coordinate at `pos`, as C `getbits_38`.
fn coordinate(buff: &[u8], pos: usize, number: u16) -> Result<f64, Error> {
    get_bits_38(buff, pos).ok_or_else(|| length_error(number))
}

/// Reads the text of `count` characters at the bit position `*pos` and moves `*pos`. Only
/// `min(count, 31)` characters are read and the position moves for them only, as in C
/// (`src/rtcm3.c:547-549`). The text ends at the first 0 byte (`strncpy`, `564`).
fn read_text(buff: &[u8], pos: &mut usize, count: usize, number: u16) -> Result<String, Error> {
    let mut bytes = Vec::new();
    for _ in 0..count.min(MAX_TEXT) {
        // 8 bits: the value fits in a byte.
        bytes.push(field(buff, *pos, CHAR_BITS, number)? as u8);
        *pos += CHAR_BITS;
    }
    Ok(text(&bytes))
}

/// The counts of the texts of 1007 (1 text), 1008 (2) and 1033 (5) and the bit position
/// after the last text. A count is read at its place in the message, which depends on the
/// earlier counts (`src/rtcm3.c:543`, `576-577`, `1071-1075`). The antenna setup id lies
/// after the first text. A length error when a count lies outside the frame or the message
/// is longer than the frame (`src/rtcm3.c:545`, `579`, `1077`).
fn text_counts(
    frame: &Rtcm3Frame,
    texts: usize,
    number: u16,
) -> Result<[usize; TEXT_COUNT], Error> {
    let buff = frame.buff();
    let mut counts = [0; TEXT_COUNT];
    let mut at = BODY_POS + STATION_ID_BITS;
    for (k, count) in counts.iter_mut().enumerate().take(texts) {
        *count = field(buff, at, COUNT_BITS, number)? as usize;
        at += COUNT_BITS + CHAR_BITS * *count;
        if k == 0 {
            at += SETUP_BITS;
        }
    }
    if at > frame.bit_len() {
        return Err(length_error(number));
    }
    Ok(counts)
}

/// The antenna setup id and the texts of 1007, 1008 and 1033 (`src/rtcm3.c:546-550`,
/// `580-587`, `1078-1097`): the setup id after the first text; the other texts follow, each
/// after its count.
fn read_texts(
    buff: &[u8],
    counts: &[usize; TEXT_COUNT],
    texts: usize,
    number: u16,
) -> Result<(u8, [String; TEXT_COUNT]), Error> {
    let mut i = BODY_POS + STATION_ID_BITS + COUNT_BITS;
    let mut out: [String; TEXT_COUNT] = Default::default();
    out[0] = read_text(buff, &mut i, counts[0], number)?;
    // 8 bits: the value fits in a byte.
    let setup = field(buff, i, SETUP_BITS, number)? as u8;
    for k in 1..texts {
        i += COUNT_BITS + if k == 1 { SETUP_BITS } else { 0 };
        out[k] = read_text(buff, &mut i, counts[k], number)?;
    }
    Ok((setup, out))
}

/// The fields that 1005 and 1006 share (`src/rtcm3.c:467-471`, `505-509`): the station id,
/// the ITRF year, the 3 coordinates (unscaled, in 0.0001 m) and the bit position after the
/// last coordinate.
fn reference_point(buff: &[u8], number: u16) -> Result<(u16, u8, [f64; 3], usize), Error> {
    let mut i = BODY_POS;
    let id = field(buff, i, STATION_ID_BITS, number)?;
    i += STATION_ID_BITS;
    let itrf = field(buff, i, ITRF_BITS, number)?;
    i += ITRF_BITS + ITRF_GAP_BITS;
    let mut rr = [0.0; 3];
    for (k, value) in rr.iter_mut().enumerate() {
        *value = coordinate(buff, i, number)?;
        i += COORD_BITS;
        if k < 2 {
            i += COORD_GAP_BITS;
        }
    }
    // The id has 12 bits and the year 6 bits, so they fit.
    Ok((id as u16, itrf as u8, rr, i))
}

impl Rtcm3Decoder {
    /// The station id test of the station and observation messages: an error when
    /// `test_staid` gives 0.
    pub(super) fn check_station(&mut self, id: u16, number: u16) -> Result<(), Error> {
        if self.test_station_id(id) {
            Ok(())
        } else {
            Err(Error::Rtcm3 {
                number,
                reason: REASON_STATION,
            })
        }
    }

    /// Sets the station position as 1005 and 1006 do (`src/rtcm3.c:487-494`, `526-533`).
    fn set_reference_point(&mut self, id: u16, itrf: u8, rr: [f64; 3], delta_type: DeltaType) {
        let station = &mut self.station;
        station.station_id = Some(id);
        station.delta_type = delta_type;
        station.position = EcefPosition::from_raw(rr.map(|x| x * POSITION_STEP));
        station.delta = [0.0; 3];
        station.itrf = itrf;
    }

    /// Message 1005: stationary RTK reference station ARP (`decode_type1005`,
    /// `src/rtcm3.c:460-496`). The size must be exactly the size of the message.
    pub(super) fn decode_1005(&mut self, frame: &Rtcm3Frame) -> Result<(), Error> {
        let buff = frame.buff();
        if BODY_POS + BODY_1005_BITS != frame.bit_len() {
            return Err(length_error(TYPE_1005));
        }
        let (id, itrf, rr, _) = reference_point(buff, TYPE_1005)?;
        self.check_station(id, TYPE_1005)?;
        self.set_reference_point(id, itrf, rr, DeltaType::Enu);
        self.station.antenna_height = 0.0;
        Ok(())
    }

    /// Message 1006: stationary RTK reference station ARP with antenna height
    /// (`decode_type1006`, `src/rtcm3.c:498-535`). The size must be at least the size of
    /// the message.
    pub(super) fn decode_1006(&mut self, frame: &Rtcm3Frame) -> Result<(), Error> {
        let buff = frame.buff();
        if BODY_POS + BODY_1006_BITS > frame.bit_len() {
            return Err(length_error(TYPE_1006));
        }
        let (id, itrf, rr, i) = reference_point(buff, TYPE_1006)?;
        let height = field(buff, i, ANT_HEIGHT_BITS, TYPE_1006)?;
        self.check_station(id, TYPE_1006)?;
        self.set_reference_point(id, itrf, rr, DeltaType::Xyz);
        self.station.antenna_height = f64::from(height) * POSITION_STEP;
        Ok(())
    }

    /// Message 1007, 1008 or 1033: the texts of a station (`decode_type1007`,
    /// `src/rtcm3.c:537-568`; `decode_type1008`, `570-605`; `decode_type1033`,
    /// `1065-1120`). `texts` is 1, 2 or 5. The station id, the antenna descriptor and the
    /// setup id are set by all; the serial number of the antenna is set by 1007 to empty,
    /// by 1008 and 1033 to the text; 1033 sets the receiver texts.
    fn decode_texts(&mut self, frame: &Rtcm3Frame, texts: usize, number: u16) -> Result<(), Error> {
        let buff = frame.buff();
        let counts = text_counts(frame, texts, number)?;
        let id = field(buff, BODY_POS, STATION_ID_BITS, number)? as u16;
        let (setup, [descriptor, serial, receiver, version, receiver_serial]) =
            read_texts(buff, &counts, texts, number)?;
        self.check_station(id, number)?;
        let station = &mut self.station;
        station.station_id = Some(id);
        station.antenna_descriptor = descriptor;
        station.antenna_setup = setup;
        station.antenna_serial = serial;
        if texts == TEXT_COUNT {
            station.receiver_type = receiver;
            station.receiver_version = version;
            station.receiver_serial = receiver_serial;
        }
        Ok(())
    }

    /// Message 1007: antenna descriptor (`src/rtcm3.c:537-568`).
    pub(super) fn decode_1007(&mut self, frame: &Rtcm3Frame) -> Result<(), Error> {
        self.decode_texts(frame, 1, TYPE_1007)
    }

    /// Message 1008: antenna descriptor and serial number (`src/rtcm3.c:570-605`).
    pub(super) fn decode_1008(&mut self, frame: &Rtcm3Frame) -> Result<(), Error> {
        self.decode_texts(frame, 2, TYPE_1008)
    }

    /// Message 1033: receiver and antenna descriptors (`src/rtcm3.c:1065-1120`).
    pub(super) fn decode_1033(&mut self, frame: &Rtcm3Frame) -> Result<(), Error> {
        self.decode_texts(frame, TEXT_COUNT, TYPE_1033)
    }

    /// Message 1230: GLONASS code-phase biases (`decode_type1230`,
    /// `src/rtcm3.c:2617-2648`). The station id is checked but the name stays. A bias that
    /// the mask leaves out, that the message is too short for, or that is -32768 is 0.
    pub(super) fn decode_1230(&mut self, frame: &Rtcm3Frame) -> Result<(), Error> {
        let buff = frame.buff();
        let bits = frame.bit_len();
        let mut i = BODY_POS;
        if i + BODY_1230_MIN_BITS >= bits {
            return Err(length_error(TYPE_1230));
        }
        let id = field(buff, i, STATION_ID_BITS, TYPE_1230)? as u16;
        i += STATION_ID_BITS;
        let align = field(buff, i, ALIGN_BITS, TYPE_1230)?;
        i += ALIGN_BITS + ALIGN_GAP_BITS;
        let mask = field(buff, i, MASK_BITS, TYPE_1230)?;
        i += MASK_BITS;
        self.check_station(id, TYPE_1230)?;
        self.station.glonass_code_phase_align = align == 1;
        self.station.glonass_code_phase_bias = [0.0; BIAS_COUNT];
        for (j, slot) in self.station.glonass_code_phase_bias.iter_mut().enumerate() {
            if i + BIAS_BITS > bits {
                break;
            }
            if mask & (1 << (BIAS_COUNT - 1 - j)) == 0 {
                continue;
            }
            let bias = get_bits(buff, i, BIAS_BITS).ok_or_else(|| length_error(TYPE_1230))?;
            i += BIAS_BITS;
            if bias != BIAS_INVALID {
                *slot = f64::from(bias) * BIAS_STEP;
            }
        }
        Ok(())
    }
}

/// How [`StationInfo::delta`] is given: C `deltype` (`src/rtklib.h:913`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeltaType {
    /// East, north and up in m (C 0). Message 1005 sets this (`src/rtcm3.c:488`).
    #[default]
    Enu,
    /// X, Y and Z in m (C 1). Message 1006 sets this (`src/rtcm3.c:527`).
    Xyz,
}

/// The data of a reference station: C `sta_t` (`src/rtklib.h:900-919`) as far as the
/// station messages fill it.
///
/// The type can get new fields in a later version. Make a value with
/// [`StationInfo::default`] and set the fields (empty texts, position and delta 0, setup id
/// 0).
///
/// Exception to the rule "no value means `None`": `position` 0 means that the station has
/// no position, as every C reader takes it (`src/convrnx.c:578`, `src/rtksvr.c:298`), and a
/// GLONASS code-phase bias is 0 when the message says "invalid" (-32768), as C does
/// (`src/rtcm3.c:2643`).
///
/// An ECEF vector cannot replace the station position.
///
/// ```compile_fail,E0308
/// use rtklib2_core::coord::EcefVector;
/// use rtklib2_formats::rtcm3::StationInfo;
/// fn replace(station: &mut StationInfo, vector: EcefVector) {
///     station.position = vector;
/// }
/// ```
///
/// Known differences from C:
///
/// - KD-RC3: a bad UTF-8 sequence of 1 to 3 text bytes becomes one U+FFFD. C keeps the
///   bytes.
/// - KD-RC4: a text count of 64 or more gives the same text as a count from 31 to 63. C
///   writes the end mark past the 64 bytes of the field (`antdes[n]`, `src/rtklib.h:291`,
///   `906-910`).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct StationInfo {
    /// Station id, C `name` as `%04d`. `None` before the first station message.
    pub station_id: Option<u16>,
    /// Raw six-bit ITRF realization field, C `itrf`. No calendar-year conversion.
    pub itrf: u8,
    /// Position of the reference point, ECEF in m (0 = none).
    pub position: EcefPosition,
    /// How `delta` is given.
    pub delta_type: DeltaType,
    /// Antenna delta in m, C `del` (the station messages set it to 0).
    pub delta: [f64; 3],
    /// Antenna height in m, C `hgt` (message 1006).
    pub antenna_height: f64,
    /// Antenna descriptor, C `antdes`.
    pub antenna_descriptor: String,
    /// Antenna setup id, C `antsetup`.
    pub antenna_setup: u8,
    /// Antenna serial number, C `antsno`.
    pub antenna_serial: String,
    /// Receiver type, C `rectype`.
    pub receiver_type: String,
    /// Receiver firmware version, C `recver`.
    pub receiver_version: String,
    /// Receiver serial number, C `recsno`.
    pub receiver_serial: String,
    /// GLONASS code-phase alignment, C `glo_cp_align` (message 1230).
    pub glonass_code_phase_align: bool,
    /// GLONASS code-phase biases in m for {L1 C/A, L1 P, L2 C/A, L2 P}, C `glo_cp_bias`.
    pub glonass_code_phase_bias: [f64; 4],
}

impl Default for StationInfo {
    fn default() -> Self {
        Self {
            station_id: None,
            itrf: 0,
            position: EcefPosition::from_raw([0.0; 3]),
            delta_type: DeltaType::default(),
            delta: [0.0; 3],
            antenna_height: 0.0,
            antenna_descriptor: String::new(),
            antenna_setup: 0,
            antenna_serial: String::new(),
            receiver_type: String::new(),
            receiver_version: String::new(),
            receiver_serial: String::new(),
            glonass_code_phase_align: false,
            glonass_code_phase_bias: [0.0; 4],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navmsg::bits::set_bitu;
    use crate::rtcm3::Rtcm3Output;

    /// Payload of message 1005 (literal made with a separate bit writer): station 611,
    /// ITRF 5, x -38692975138, y 34365713345, z 37173693757 (units 0.0001 m). Values
    /// checked against the bit fields by an own Python reader.
    const PAYLOAD_1005: [u8; 19] = [
        0x3E, 0xD2, 0x63, 0x14, 0x36, 0xFD, 0xB8, 0x0D, 0xDE, 0x08, 0x00, 0x5B, 0x2B, 0xC1, 0x08,
        0xA7, 0xB9, 0x8D, 0x3D,
    ];

    /// Payload of message 1006: the same with the number 1006 (0x3EE) and the antenna
    /// height 0x3039 = 12345 (0.0001 m).
    const PAYLOAD_1006: [u8; 21] = [
        0x3E, 0xE2, 0x63, 0x14, 0x36, 0xFD, 0xB8, 0x0D, 0xDE, 0x08, 0x00, 0x5B, 0x2B, 0xC1, 0x08,
        0xA7, 0xB9, 0x8D, 0x3D, 0x30, 0x39,
    ];

    /// Decodes one payload with a new decoder.
    fn decode(payload: &[u8]) -> (Rtcm3Decoder, Result<Rtcm3Output, Error>) {
        let frame = Rtcm3Frame::from_payload(payload).unwrap();
        let mut decoder = Rtcm3Decoder::new();
        let result = decoder.decode_frame(&frame);
        (decoder, result)
    }

    /// The position of the literal payloads: the integers times 0.0001, as C
    /// `rr[j]*0.0001`.
    fn literal_position() -> [f64; 3] {
        [
            -38_692_975_138_f64 * 0.0001,
            34_365_713_345_f64 * 0.0001,
            37_173_693_757_f64 * 0.0001,
        ]
    }

    /// 1005: every field of the literal (`src/rtcm3.c:467-471`, `487-494`).
    #[test]
    fn type_1005_reads_the_literal() {
        let (decoder, result) = decode(&PAYLOAD_1005);
        assert!(matches!(result, Ok(Rtcm3Output::Station(_))));
        let station = decoder.station();
        assert_eq!(station.station_id, Some(611));
        assert_eq!(station.itrf, 5);
        assert_eq!(station.position.into_array(), literal_position());
        assert_eq!(station.delta, [0.0; 3]);
        assert_eq!(station.antenna_height, 0.0);
        assert_eq!(station.delta_type, DeltaType::Enu);
    }

    /// 1005 needs exactly 19 payload bytes (`i+140==rtcm->len*8`, `src/rtcm3.c:466`).
    #[test]
    fn type_1005_needs_the_exact_size() {
        for size in [18, 20] {
            let mut payload = PAYLOAD_1005.to_vec();
            payload.resize(size, 0);
            let (decoder, result) = decode(&payload);
            assert!(matches!(result, Err(Error::Rtcm3 { number: 1005, .. })));
            assert_eq!(decoder.station(), &StationInfo::default());
        }
    }

    /// 1006: the position as 1005, the height and the delta type (`src/rtcm3.c:509-510`,
    /// `527`, `532`).
    #[test]
    fn type_1006_reads_the_literal() {
        let (decoder, result) = decode(&PAYLOAD_1006);
        assert!(matches!(result, Ok(Rtcm3Output::Station(_))));
        let station = decoder.station();
        assert_eq!(station.station_id, Some(611));
        assert_eq!(station.position.into_array(), literal_position());
        assert_eq!(station.antenna_height, 12_345.0 * 0.0001);
        assert_eq!(station.delta_type, DeltaType::Xyz);
    }

    /// 1006 needs at least 21 payload bytes (`i+156<=rtcm->len*8`, `src/rtcm3.c:504`); a
    /// longer message is read as well.
    #[test]
    fn type_1006_needs_the_minimum_size() {
        let (_, result) = decode(&PAYLOAD_1006[..20]);
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1006, .. })));
        let mut longer = PAYLOAD_1006.to_vec();
        longer.push(0xFF);
        let (decoder, result) = decode(&longer);
        assert!(result.is_ok());
        assert_eq!(decoder.station().antenna_height, 12_345.0 * 0.0001);
    }

    /// The first 3 payload bytes of a station message: the number (12 bits) and the station
    /// id (12 bits). Everything after them is byte aligned in 1007, 1008 and 1033.
    fn head(number: u16, id: u16) -> Vec<u8> {
        vec![
            (number >> 4) as u8,
            ((number & 0xF) << 4) as u8 | (id >> 8) as u8,
            (id & 0xFF) as u8,
        ]
    }

    /// A payload of the text messages: the head, then each part as it is.
    fn message(number: u16, id: u16, parts: &[&[u8]]) -> Vec<u8> {
        let mut payload = head(number, id);
        for part in parts {
            payload.extend_from_slice(part);
        }
        payload
    }

    /// A text with its count byte: `[len, text...]`.
    fn counted(text: &[u8]) -> Vec<u8> {
        let mut out = vec![text.len() as u8];
        out.extend_from_slice(text);
        out
    }

    /// 1007 (`src/rtcm3.c:543-566`): descriptor and setup id; the serial number is cleared.
    #[test]
    fn type_1007_sets_descriptor_and_clears_serial() {
        let mut decoder = Rtcm3Decoder::new();
        let first = message(1008, 7, &[&counted(b"X"), &[1], &counted(b"SERIAL")]);
        decoder
            .decode_frame(&Rtcm3Frame::from_payload(&first).unwrap())
            .unwrap();
        assert_eq!(decoder.station().antenna_serial, "SERIAL");
        let payload = message(1007, 7, &[&counted(b"ABCD"), &[7]]);
        let frame = Rtcm3Frame::from_payload(&payload).unwrap();
        assert!(decoder.decode_frame(&frame).is_ok());
        let station = decoder.station();
        assert_eq!(station.station_id, Some(7));
        assert_eq!(station.antenna_descriptor, "ABCD");
        assert_eq!(station.antenna_setup, 7);
        assert_eq!(station.antenna_serial, "");
        // one byte less than the size of the counts (`i+28+8*n<=len*8`, line 545)
        let short = Rtcm3Frame::from_payload(&payload[..payload.len() - 1]).unwrap();
        let result = Rtcm3Decoder::new().decode_frame(&short);
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1007, .. })));
    }

    /// A count above 31 (`src/rtcm3.c:547-550`): 31 characters are read and the cursor
    /// stops there, so the setup id is the 32nd character of the text.
    #[test]
    fn type_1007_count_above_31_reads_the_setup_from_the_text() {
        let text: Vec<u8> = (0..40).map(|k| 0x41 + k).collect();
        let payload = message(1007, 7, &[&counted(&text), &[9]]);
        let (decoder, result) = decode(&payload);
        assert!(result.is_ok());
        let station = decoder.station();
        assert_eq!(station.antenna_descriptor.as_bytes(), &text[..31]);
        // the character with index 31 is 0x41 + 31 = 0x60
        assert_eq!(station.antenna_setup, 0x60);
    }

    /// 1008 (`src/rtcm3.c:576-603`): descriptor, setup id and serial number. With a count
    /// of 40 the serial number is read after `i+=8+8` from the cursor, which lies in the
    /// descriptor.
    #[test]
    fn type_1008_reads_descriptor_and_serial() {
        let payload = message(1008, 611, &[&counted(b"AN"), &[3], &counted(b"SN12")]);
        let (decoder, result) = decode(&payload);
        assert!(result.is_ok());
        let station = decoder.station();
        assert_eq!(station.antenna_descriptor, "AN");
        assert_eq!(station.antenna_setup, 3);
        assert_eq!(station.antenna_serial, "SN12");

        let text: Vec<u8> = (0..40).map(|k| 0x41 + k).collect();
        let payload = message(1008, 611, &[&counted(&text), &[9], &counted(b"xyz")]);
        let (decoder, result) = decode(&payload);
        assert!(result.is_ok());
        let station = decoder.station();
        assert_eq!(station.antenna_setup, 0x60);
        // the cursor is at the character 31 after the setup id; `i+=8+8` moves it to 33
        assert_eq!(station.antenna_serial.as_bytes(), &text[33..36]);
    }

    /// 1033 (`src/rtcm3.c:1065-1120`): the 5 texts and the setup id, and the text rules.
    #[test]
    fn type_1033_reads_all_texts() {
        let payload = message(
            1033,
            4095,
            &[
                &counted(b"ANT"),
                &[9],
                &counted(b"S1"),
                &counted(b"TRIMBLE NETR9"),
                &counted(b"4.62"),
                &counted(b"RSN"),
            ],
        );
        let (decoder, result) = decode(&payload);
        assert!(result.is_ok());
        let station = decoder.station();
        assert_eq!(station.station_id, Some(4095));
        assert_eq!(station.antenna_descriptor, "ANT");
        assert_eq!(station.antenna_setup, 9);
        assert_eq!(station.antenna_serial, "S1");
        assert_eq!(station.receiver_type, "TRIMBLE NETR9");
        assert_eq!(station.receiver_version, "4.62");
        assert_eq!(station.receiver_serial, "RSN");
    }

    /// A text ends at a 0 byte (`strncpy`, `src/rtcm3.c:1114`); a byte that is not UTF-8
    /// gives U+FFFD (KD-RC3); a count of 64 or more gives the text of 31 characters and no
    /// panic (KD-RC4).
    #[test]
    fn texts_end_at_zero_and_replace_bad_bytes() {
        let empty: &[u8] = &[0];
        let payload = message(
            1033,
            1,
            &[
                &counted(b"A"),
                &[0],
                &counted(b""),
                &counted(&[b'A', b'B', 0, b'C', b'D']),
                &counted(&[b'x', 0xFF]),
                empty,
            ],
        );
        let (decoder, result) = decode(&payload);
        assert!(result.is_ok());
        let station = decoder.station();
        assert_eq!(station.receiver_type, "AB");
        assert_eq!(station.receiver_version, "x\u{FFFD}");
        assert_eq!(station.receiver_serial, "");

        let text = vec![b'T'; 64];
        let payload = message(1007, 1, &[&counted(&text), &[5]]);
        let (decoder, result) = decode(&payload);
        assert!(result.is_ok());
        assert_eq!(decoder.station().antenna_descriptor, "T".repeat(31));
        let payload = message(1007, 1, &[&counted(&text[..40]), &[5]]);
        let (other, _) = decode(&payload);
        assert_eq!(other.station().antenna_descriptor, "T".repeat(31));
        // Count 200 (0xC8, top bit set) is read as unsigned: 31 characters, as count 64.
        let text = vec![b'T'; 200];
        let payload = message(1007, 1, &[&counted(&text), &[5]]);
        let (decoder, result) = decode(&payload);
        assert!(result.is_ok());
        assert_eq!(decoder.station().antenna_descriptor, "T".repeat(31));
    }

    /// 1007 with a count whose full length (`64 + 8 * 40` bits, `src/rtcm3.c:545`) is above
    /// the buffer: an error, though the 31 characters that are read would fit.
    #[test]
    fn text_count_is_checked_with_the_full_length() {
        let text: Vec<u8> = (0..40).map(|k| 0x41 + k).collect();
        let mut payload = message(1007, 7, &[&counted(&text), &[9]]);
        payload.truncate(3 + 1 + 32);
        let (decoder, result) = decode(&payload);
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1007, .. })));
        assert_eq!(decoder.station(), &StationInfo::default());
    }

    /// 1006 and the text messages with another station id than 1005 (`src/rtcm3.c:524`,
    /// `561`, `598`, `1108`): an error and the station does not change. A reject sets the
    /// stored id to 0 (`src/rtcm3.c:295`), so each case starts after a new 1005.
    #[test]
    fn other_station_id_changes_nothing() {
        let (mut decoder, _) = decode(&PAYLOAD_1005);
        let before = decoder.station().clone();
        let mut payload = PAYLOAD_1006;
        set_bitu(&mut payload, 12, 12, 612).unwrap();
        let frame = Rtcm3Frame::from_payload(&payload).unwrap();
        let result = decoder.decode_frame(&frame);
        assert!(matches!(
            result,
            Err(Error::Rtcm3 {
                number: 1006,
                reason: REASON_STATION
            })
        ));
        assert_eq!(decoder.station(), &before);
        let (mut decoder, _) = decode(&PAYLOAD_1005);
        let payload = message(
            1033,
            612,
            &[
                &counted(b"ANT"),
                &[1],
                &counted(b"S"),
                &counted(b"R"),
                &counted(b"V"),
                &counted(b"N"),
            ],
        );
        let frame = Rtcm3Frame::from_payload(&payload).unwrap();
        let result = decoder.decode_frame(&frame);
        assert!(matches!(
            result,
            Err(Error::Rtcm3 {
                number: 1033,
                reason: REASON_STATION
            })
        ));
        assert_eq!(decoder.station(), &before);
    }

    /// Fields of 1006 with the top bit set are unsigned: id 4095, ITRF 63, height 65535.
    #[test]
    fn top_bits_are_unsigned() {
        let mut payload = PAYLOAD_1006;
        set_bitu(&mut payload, 12, 12, 4095).unwrap();
        set_bitu(&mut payload, 24, 6, 63).unwrap();
        set_bitu(&mut payload, 152, 16, 0xFFFF).unwrap();
        let (decoder, result) = decode(&payload);
        assert!(result.is_ok());
        let station = decoder.station();
        assert_eq!(station.station_id, Some(4095));
        assert_eq!(station.itrf, 63);
        assert_eq!(station.antenna_height, 65_535.0 * 0.0001);
    }

    /// 1230 (`src/rtcm3.c:2617-2648`): the payload after the head is the flag and the mask
    /// (1 byte: flag, 3 bits, mask) and the biases of 16 bits each.
    fn glonass_payload(id: u16, align: bool, mask: u8, biases: &[i16]) -> Vec<u8> {
        let mut payload = head(1230, id);
        payload.push(u8::from(align) << 7 | mask);
        for bias in biases {
            payload.extend_from_slice(&bias.to_be_bytes());
        }
        payload
    }

    /// The size rule of 1230 (line 2621) and the masked biases.
    #[test]
    fn type_1230_reads_masked_biases() {
        // 4 payload bytes: `i+20>=len*8` is an error; 5 bytes with mask 0 are valid.
        let mut payload = glonass_payload(611, true, 0, &[]);
        assert_eq!(payload.len(), 4);
        let (_, result) = decode(&payload);
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1230, .. })));
        payload.push(0);
        let (decoder, result) = decode(&payload);
        assert!(matches!(result, Ok(Rtcm3Output::Station(_))));
        assert!(decoder.station().glonass_code_phase_align);
        assert_eq!(decoder.station().glonass_code_phase_bias, [0.0; 4]);
        // The message does not set the name (C sets no name in 1230).
        assert_eq!(decoder.station().station_id, None);
        // mask 1010: the biases belong to L1 C/A and L2 C/A; -32768 is 0.
        let (decoder, _) = decode(&glonass_payload(611, false, 0b1010, &[100, -32768]));
        assert_eq!(
            decoder.station().glonass_code_phase_bias,
            [100.0 * 0.02, 0.0, 0.0, 0.0]
        );
        assert!(!decoder.station().glonass_code_phase_align);
        // mask 1111 with 2 values: the loop stops when the bits end (line 2640).
        let (decoder, result) = decode(&glonass_payload(611, false, 0b1111, &[100, -50]));
        assert!(result.is_ok());
        assert_eq!(
            decoder.station().glonass_code_phase_bias,
            [100.0 * 0.02, -50.0 * 0.02, 0.0, 0.0]
        );
    }

    /// The mask of 1230 is read from the top bit (`src/rtcm3.c:2641`, `1<<(3-j)`): the
    /// biases go to the slots whose mask bit is set, in the order of the bits.
    #[test]
    fn type_1230_skips_the_slots_of_clear_mask_bits() {
        let (decoder, result) = decode(&glonass_payload(611, false, 0b0101, &[100, 200]));
        assert!(result.is_ok());
        assert_eq!(
            decoder.station().glonass_code_phase_bias,
            [0.0, 100.0 * 0.02, 0.0, 200.0 * 0.02]
        );
    }

    /// 1230 after 1005: the station name stays (line 2634 tests the id only), and another
    /// id is an error.
    #[test]
    fn type_1230_keeps_the_station_id() {
        let mut decoder = Rtcm3Decoder::new();
        let frame = Rtcm3Frame::from_payload(&PAYLOAD_1005).unwrap();
        decoder.decode_frame(&frame).unwrap();
        let payload = glonass_payload(611, true, 0b1000, &[-3]);
        let frame = Rtcm3Frame::from_payload(&payload).unwrap();
        assert!(decoder.decode_frame(&frame).is_ok());
        assert_eq!(decoder.station().station_id, Some(611));
        assert_eq!(decoder.station().position.into_array(), literal_position());
        assert_eq!(decoder.station().glonass_code_phase_bias[0], -3.0 * 0.02);
        let payload = glonass_payload(612, true, 0b1000, &[-3]);
        let frame = Rtcm3Frame::from_payload(&payload).unwrap();
        assert!(decoder.decode_frame(&frame).is_err());
    }

    /// A later 1230 first clears all four biases (`src/rtcm3.c:2637-2639`): a slot that its
    /// mask leaves out or that it marks -32768 is 0, not the value of the earlier 1230.
    #[test]
    fn type_1230_clears_the_biases_of_an_earlier_1230() {
        let mut decoder = Rtcm3Decoder::new();
        let payload = glonass_payload(611, true, 0b1111, &[100, 200, 300, 400]);
        let frame = Rtcm3Frame::from_payload(&payload).unwrap();
        decoder.decode_frame(&frame).unwrap();
        assert_eq!(
            decoder.station().glonass_code_phase_bias,
            [100.0 * 0.02, 200.0 * 0.02, 300.0 * 0.02, 400.0 * 0.02]
        );
        // mask 1010: slot 0 holds -32768 (invalid), slots 1 and 3 have no mask bit.
        let payload = glonass_payload(611, false, 0b1010, &[-32768, 50]);
        let frame = Rtcm3Frame::from_payload(&payload).unwrap();
        decoder.decode_frame(&frame).unwrap();
        assert_eq!(
            decoder.station().glonass_code_phase_bias,
            [0.0, 0.0, 50.0 * 0.02, 0.0]
        );
        assert!(!decoder.station().glonass_code_phase_align);
    }
}
