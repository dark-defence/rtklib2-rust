// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The encoders of the station messages 1005, 1006, 1007, 1008, 1033 and 1230.
//!
//! The encoders write the station of the encoder.
//!
//! The values of the constants of this module are RTKLIB-EX values, unless a doc says
//! otherwise.

use super::encoder::{Rtcm3Encoder, floor_i64, round_i64};
use super::frame::NUMBER_BITS;
use super::station::{
    ALIGN_BITS, ALIGN_GAP_BITS, ANT_HEIGHT_BITS, BIAS_BITS, BIAS_COUNT, BIAS_INVALID, BIAS_STEP,
    CHAR_BITS, COUNT_BITS, ITRF_BITS, MASK_BITS, MAX_TEXT, POSITION_STEP, SETUP_BITS,
    STATION_ID_BITS, TYPE_1005, TYPE_1006, TYPE_1007, TYPE_1008, TYPE_1033, TYPE_1230,
};
use crate::Error;
use crate::navmsg::bits::{BITS_38_HIGH, BITS_38_LOW, BITS_38_SCALE, BitWriter};

/// Largest antenna height in m that is written.
const HEIGHT_MAX: f64 = 6.5535;

/// The ITRF realization year: always 0.
const ITRF_YEAR: u32 = 0;

/// Width of an indicator bit.
const INDICATOR_BITS: usize = 1;

/// GPS indicator: always 1.
const GPS_INDICATOR: u32 = 1;

/// GLONASS indicator: always 1.
const GLONASS_INDICATOR: u32 = 1;

/// Galileo indicator: always 0.
const GALILEO_INDICATOR: u32 = 0;

/// Reference station indicator: always 0.
const REFERENCE_STATION_INDICATOR: u32 = 0;

/// Oscillator indicator: always 1.
const OSCILLATOR_INDICATOR: u32 = 1;

/// Reserved bit: always 0.
const RESERVED_BIT: u32 = 0;

/// Width of the quarter cycle indicator.
const QUARTER_CYCLE_BITS: usize = 2;

/// Quarter cycle indicator: always 0.
const QUARTER_CYCLE: u32 = 0;

/// Reserved bits of message 1230: always 0.
const RESERVED_1230: u32 = 0;

/// Mask of the GLONASS signals of message 1230: always 15.
const SIGNAL_MASK: u32 = 15;

/// Largest bias in units that a 16-bit signed field holds.
const BIAS_MAX: i64 = 32767;

/// The reason of the error for a position that the 38-bit field cannot hold (KD-RW2 of
/// `rtklib2_formats::rtcm3::Rtcm3Encoder`). This text is of this crate.
const REASON_POSITION: &str = "station position is not finite or is outside the 38-bit field";

/// Writes a 38-bit field: the value divided by 64 and floored as a 32-bit signed number,
/// then the rest in 6 bits. The caller gives `p/0.0001` and no rounding, as RTKLIB-EX
/// does.
///
/// For a small negative value the rest is 64, which the 6 bits write as 0, so the field
/// holds -64 units: the result of RTKLIB-EX, kept.
///
/// Gives `None` and writes nothing when the value is NaN or the high part does not fit 32
/// bits (the value is below -2^37 or 2^37 and above), where the cast of RTKLIB-EX is
/// undefined (known difference KD-RW2 of the documentation of `Rtcm3Encoder`).
fn set_bits_38(writer: &mut BitWriter, value: f64) -> Option<()> {
    let high = i32::try_from(floor_i64(value / BITS_38_SCALE)?).ok()?;
    // The rest, a value in 0 to 64, is cast to an unsigned 32-bit integer: the cast cuts
    // toward 0.
    let low = (value - f64::from(high) * BITS_38_SCALE) as u32;
    writer.signed(BITS_38_HIGH, high);
    writer.unsigned(BITS_38_LOW, low);
    Some(())
}

impl Rtcm3Encoder {
    /// Message 1005.
    pub(super) fn encode_1005(&self, writer: &mut BitWriter) -> Result<(), Error> {
        self.write_reference_station(writer, TYPE_1005)
    }

    /// Message 1006: message 1005 and the antenna height.
    pub(super) fn encode_1006(&self, writer: &mut BitWriter) -> Result<(), Error> {
        self.write_reference_station(writer, TYPE_1006)?;
        writer.unsigned(ANT_HEIGHT_BITS, height_units(self.station.antenna_height));
        Ok(())
    }

    /// Message 1230: the GLONASS code-phase alignment flag and four biases.
    pub(super) fn encode_1230(&self, writer: &mut BitWriter) {
        self.write_header(writer, TYPE_1230);
        writer.unsigned(ALIGN_BITS, u32::from(self.station.glonass_code_phase_align));
        writer.unsigned(ALIGN_GAP_BITS, RESERVED_1230);
        writer.unsigned(MASK_BITS, SIGNAL_MASK);
        for bias in &self.station.glonass_code_phase_bias[..BIAS_COUNT] {
            writer.signed(BIAS_BITS, bias_units(*bias));
        }
    }

    /// The message number and the station id, the start of every station message.
    fn write_header(&self, writer: &mut BitWriter, number: u16) {
        writer.unsigned(NUMBER_BITS, u32::from(number));
        writer.unsigned(STATION_ID_BITS, u32::from(self.station_id));
    }

    /// Message 1007: the antenna descriptor and the setup id.
    pub(super) fn encode_1007(&self, writer: &mut BitWriter) {
        self.write_descriptor(writer, TYPE_1007);
    }

    /// The start of 1007, 1008 and 1033: number, station id, antenna descriptor and setup
    /// id.
    fn write_descriptor(&self, writer: &mut BitWriter, number: u16) {
        self.write_header(writer, number);
        write_text(writer, &self.station.antenna_descriptor);
        writer.unsigned(SETUP_BITS, u32::from(self.station.antenna_setup));
    }

    /// Message 1008: message 1007 and the antenna serial number.
    pub(super) fn encode_1008(&self, writer: &mut BitWriter) {
        self.write_descriptor(writer, TYPE_1008);
        write_text(writer, &self.station.antenna_serial);
    }

    /// Message 1033: the antenna and receiver texts.
    pub(super) fn encode_1033(&self, writer: &mut BitWriter) {
        self.write_descriptor(writer, TYPE_1033);
        write_text(writer, &self.station.antenna_serial);
        write_text(writer, &self.station.receiver_type);
        write_text(writer, &self.station.receiver_version);
        write_text(writer, &self.station.receiver_serial);
    }

    /// The fields that 1005 and 1006 share: number, station id, indicators and the three
    /// coordinates. Gives [`Error::Rtcm3`] for a coordinate that the field cannot hold.
    fn write_reference_station(&self, writer: &mut BitWriter, number: u16) -> Result<(), Error> {
        let position_error = || Error::Rtcm3 {
            number,
            reason: REASON_POSITION,
        };
        let [x, y, z] = self.station.position.into_array();
        self.write_header(writer, number);
        writer.unsigned(ITRF_BITS, ITRF_YEAR);
        for indicator in [
            GPS_INDICATOR,
            GLONASS_INDICATOR,
            GALILEO_INDICATOR,
            REFERENCE_STATION_INDICATOR,
        ] {
            writer.unsigned(INDICATOR_BITS, indicator);
        }
        set_bits_38(writer, x / POSITION_STEP).ok_or_else(position_error)?;
        writer.unsigned(INDICATOR_BITS, OSCILLATOR_INDICATOR);
        writer.unsigned(INDICATOR_BITS, RESERVED_BIT);
        set_bits_38(writer, y / POSITION_STEP).ok_or_else(position_error)?;
        writer.unsigned(QUARTER_CYCLE_BITS, QUARTER_CYCLE);
        set_bits_38(writer, z / POSITION_STEP).ok_or_else(position_error)
    }
}

/// Writes a text as RTKLIB-EX does: the count, then the bytes of the text up to the
/// first 0 byte, at most 31. A longer text is cut, in the middle of a multi-byte
/// character too.
fn write_text(writer: &mut BitWriter, text: &str) {
    let bytes = text.as_bytes();
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let bytes = &bytes[..end.min(MAX_TEXT)];
    // At most 31, so the count fits in 8 bits.
    writer.unsigned(COUNT_BITS, bytes.len() as u32);
    for &byte in bytes {
        writer.unsigned(CHAR_BITS, u32::from(byte));
    }
}

/// A GLONASS code-phase bias of message 1230 in units of 0.02 m: the rounded bias, or
/// -32768 (invalid) when it is outside the 16-bit field or NaN (KD-RW3 of
/// `rtklib2_formats::rtcm3::Rtcm3Encoder`).
fn bias_units(bias: f64) -> i32 {
    match round_i64(bias / BIAS_STEP) {
        Some(units) if units > i64::from(BIAS_INVALID) && units <= BIAS_MAX => units as i32,
        _ => BIAS_INVALID,
    }
}

/// The antenna height of message 1006 in units of 0.0001 m: the rounded height when it is
/// in 0 to 6.5535 m, else 0 (also for NaN).
fn height_units(height: f64) -> u32 {
    if (0.0..=HEIGHT_MAX).contains(&height) {
        round_i64(height / POSITION_STEP).map_or(0, |units| units as u32)
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    //! Source of the expected rules: the RTKLIB-EX source (read), unless a test names
    //! another source.

    use super::*;
    use crate::navmsg::bits::{get_bits_38, get_bitu};
    use crate::rtcm3::StationInfo;

    /// The 38-bit field of the coordinate `p` (m), read back from the bits.
    fn field_of(p: f64) -> Option<f64> {
        let mut writer = BitWriter::new();
        set_bits_38(&mut writer, p / POSITION_STEP)?;
        assert_eq!(writer.pos(), 38);
        get_bits_38(&writer.into_bytes(), 0)
    }

    /// The limits of the field are +-2^37 = 137438953472 units, worked out by hand. A
    /// value outside them, and NaN or infinity, give `None`: known difference KD-RW2 of
    /// the documentation of `Rtcm3Encoder`, where RTKLIB-EX converts with an undefined
    /// cast. Expected values follow the rule of rtklib2 for those cases.
    #[test]
    fn coordinate_field_has_38_bits() {
        assert_eq!(field_of(13743895.3471), Some(137_438_953_471.0));
        assert_eq!(field_of(13743895.3472), None);
        assert_eq!(field_of(-13743895.3472), Some(-137_438_953_472.0));
        assert_eq!(field_of(-13743895.3473), None);
        for p in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(field_of(p), None);
        }
    }

    /// The value `p/0.0001` is floored: 3404918.7259 gives a value just below
    /// 34049187259, so 34049187258; -3869297.51385 is -38692975138.5, so -38692975139.
    #[test]
    fn coordinate_is_divided_and_floored_as_in_c() {
        assert_eq!(field_of(3404918.7259), Some(34_049_187_258.0));
        assert_eq!(field_of(-3869297.51385), Some(-38_692_975_139.0));
        // high -1, rest 64 written as 0: -64 units
        assert_eq!(field_of(-1e-20), Some(-64.0));
        // high -1, rest 63.99999999999999 cut to 63: -1 unit
        assert_eq!(field_of(-4e-19), Some(-1.0));
    }

    /// Antenna height: 0 to 6.5535 m in units of 0.0001 m, else 0.
    #[test]
    fn height_is_rounded_in_range_and_zero_outside() {
        for (height, units) in [
            (6.5535, 65535),
            (6.5535000000000005, 0),
            (0.00005, 1),
            (0.000049999, 0),
            (-0.0, 0),
            (-1e-9, 0),
            (f64::NAN, 0),
            (f64::INFINITY, 0),
            // `0.0 <= height` is tested first, so a negative height is 0 whatever its
            // rounding
            (-0.5, 0),
            (-0.0001, 0),
            (-0.00004, 0),
            (0.0, 0),
            (0.0001, 1),
            (6.5534, 65534),
            (7.0, 0),
        ] {
            assert_eq!(height_units(height), units, "{height}");
        }
    }

    /// An encoder with a station id and a position.
    fn encoder_at(position: [f64; 3], height: f64) -> Rtcm3Encoder {
        let station = StationInfo {
            position: rtklib2_core::coord::EcefPosition::from_raw(position),
            antenna_height: height,
            ..StationInfo::default()
        };
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_station(station);
        encoder.set_station_id(611).unwrap();
        encoder
    }

    /// The bit layout of 1005 and 1006: 12 + 12 + 6 + 4 bits, x at bit 34, the oscillator
    /// bit at 72, y at 74, the quarter cycle at 112, z at 114, the height at 152.
    #[test]
    fn messages_1005_and_1006_have_the_c_layout() {
        let position = [3404918.7259, -3869297.51385, 0.5];
        let mut encoder = encoder_at(position, 1.2345);
        let frame = encoder.encode(1005, false).unwrap();
        // station messages do not write the multiple message bit
        assert_eq!(encoder.encode(1005, true).unwrap(), frame);
        let bits = |pos, len| get_bitu(frame.payload(), pos, len).unwrap();
        assert_eq!(frame.payload().len(), 19);
        assert_eq!((bits(0, 12), bits(12, 12), bits(24, 6)), (1005, 611, 0));
        // GPS 1, GLONASS 1, Galileo 0, reference station 0; oscillator 1, reserved 0
        assert_eq!((bits(30, 4), bits(72, 2), bits(112, 2)), (0b1100, 0b10, 0));
        for (pos, p) in [(34, position[0]), (74, position[1]), (114, position[2])] {
            let read = get_bits_38(frame.payload(), pos);
            assert_eq!(read, field_of(p));
        }
        let frame = encoder.encode(1006, false).unwrap();
        let bits = |pos, len| get_bitu(frame.payload(), pos, len).unwrap();
        assert_eq!(frame.payload().len(), 21);
        assert_eq!(
            (bits(0, 12), bits(12, 12), bits(152, 16)),
            (1006, 611, 12345)
        );
        // 6.5535 m is 65535 units: the top bit of the unsigned field is set
        let frame = encoder_at(position, 6.5535).encode(1006, false).unwrap();
        assert_eq!(get_bitu(frame.payload(), 152, 16), Some(65535));
    }

    /// Known difference KD-RW2 of the documentation of `Rtcm3Encoder`: a coordinate that
    /// is not finite or does not fit the 38-bit field gives an error with the message
    /// number, where RTKLIB-EX converts with an undefined cast. Expected values follow
    /// rtklib2's rule.
    #[test]
    fn position_outside_the_field_is_an_error() {
        for position in [
            [1e9, 0.0, 0.0],
            [0.0, f64::NAN, 0.0],
            [0.0, 0.0, f64::INFINITY],
        ] {
            let mut encoder = encoder_at(position, 0.0);
            for number in [1005, 1006] {
                match encoder.encode(number, false) {
                    Err(Error::Rtcm3 {
                        number: found,
                        reason,
                    }) => {
                        assert_eq!(found, number);
                        assert_eq!(
                            reason,
                            "station position is not finite or is outside the 38-bit field"
                        );
                    }
                    other => panic!("{position:?}: {other:?}"),
                }
            }
        }
    }

    /// The bytes that `write_text` writes for `text`.
    fn text_bytes(text: &str) -> Vec<u8> {
        let mut writer = BitWriter::new();
        write_text(&mut writer, text);
        writer.into_bytes()
    }

    /// Count, then the bytes up to the first 0 byte, at most 31.
    #[test]
    fn text_is_a_count_and_at_most_31_bytes() {
        assert_eq!(text_bytes(""), [0]);
        assert_eq!(text_bytes("AB\0CD"), [2, b'A', b'B']);
        assert_eq!(text_bytes("\u{e9}"), [2, 0xC3, 0xA9]);
        let long = "0123456789".repeat(4);
        assert_eq!(text_bytes(&long[..30])[0], 30);
        assert_eq!(text_bytes(&long[..31])[0], 31);
        let cut = text_bytes(&long[..32]);
        assert_eq!((cut[0], cut.len()), (31, 32));
        assert_eq!(cut[1..], long.as_bytes()[..31]);
    }

    /// The order of the fields of 1007, 1008 and 1033, worked out by hand: number and id
    /// take 3 bytes.
    #[test]
    fn messages_1007_1008_and_1033_have_the_c_order() {
        let station = StationInfo {
            antenna_descriptor: "AD".into(),
            antenna_setup: 7,
            antenna_serial: "S".into(),
            receiver_type: "RT".into(),
            receiver_version: String::new(),
            receiver_serial: "R".into(),
            ..StationInfo::default()
        };
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_station(station);
        let payload = |encoder: &mut Rtcm3Encoder, number| {
            encoder.encode(number, false).unwrap().payload().to_vec()
        };
        // 1007 = 0x3EF, id 0: 3E F0 00, then 2 "AD", setup 7
        assert_eq!(
            payload(&mut encoder, 1007),
            [0x3E, 0xF0, 0x00, 2, b'A', b'D', 7]
        );
        // 1008 = 0x3F0
        assert_eq!(
            payload(&mut encoder, 1008),
            [0x3F, 0x00, 0x00, 2, b'A', b'D', 7, 1, b'S']
        );
        // 1033 = 0x409: antenna serial, receiver type, empty version, receiver serial
        assert_eq!(
            payload(&mut encoder, 1033),
            [
                0x40, 0x90, 0x00, 2, b'A', b'D', 7, 1, b'S', 2, b'R', b'T', 0, 1, b'R'
            ]
        );
    }

    /// The bias rule with values worked out by hand: the unit is 0.02 m, so 655.34 m is
    /// 32767 units and 655.35 m is 32767.5, which rounds to 32768. The NaN, infinite and
    /// huge cases are the known difference KD-RW3 of the documentation of
    /// `Rtcm3Encoder`: -32768 (invalid), where RTKLIB-EX has an undefined cast. Expected
    /// values follow rtklib2's rule.
    #[test]
    fn bias_is_rounded_and_invalid_outside_the_field() {
        for (bias, units) in [
            (655.34, 32767),
            (655.33, 32767),
            (655.35, -32768),
            (-655.34, -32767),
            (-655.35, -32767),
            (-655.36, -32768),
            // 655.36 is 32768 units, one above the field; -655.38 is -32769 units
            (655.36, -32768),
            (-655.38, -32768),
            (655.32, 32766),
            (0.01, 1),
            (-0.01, 0),
            (1e300, -32768),
            (-1e300, -32768),
            (f64::INFINITY, -32768),
            (f64::NEG_INFINITY, -32768),
            (f64::NAN, -32768),
        ] {
            assert_eq!(bias_units(bias), units, "{bias}");
        }
    }

    /// Message 1230 = 0x4CE, id 0: 4C E0 00, then the flag, 3 zero bits and the mask
    /// 1111 in byte 3, then 4 times 16 bits. The new encoder writes the flag 0 and the 4
    /// biases 0: known difference KD-RW4 of the documentation of `Rtcm3Encoder`, where
    /// RTKLIB-EX writes what the memory holds. The bias 1e300 is written as -32768
    /// (bytes 0x80 0x00): known difference KD-RW3 of the same documentation, where the
    /// cast of RTKLIB-EX is undefined. Expected values follow the rule of rtklib2 for
    /// those two cases.
    #[test]
    fn message_1230_has_the_c_layout() {
        let mut encoder = Rtcm3Encoder::new();
        let frame = encoder.encode(1230, false).unwrap();
        assert_eq!(
            frame.payload(),
            [0x4C, 0xE0, 0x00, 0x0F, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        let station = StationInfo {
            glonass_code_phase_align: true,
            // 32767 units, -1 unit, 0, invalid
            glonass_code_phase_bias: [655.34, -0.02, 0.0, 1e300],
            ..StationInfo::default()
        };
        encoder.set_station(station);
        let frame = encoder.encode(1230, false).unwrap();
        assert_eq!(
            frame.payload(),
            [
                0x4C, 0xE0, 0x00, 0x8F, 0x7F, 0xFF, 0xFF, 0xFF, 0, 0, 0x80, 0
            ]
        );
    }
}
