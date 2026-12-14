// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The encoders of the ephemeris messages 1019, 1020, 1042, 1044, 1045 and 1046.
//!
//! The encoders port `encode_type1019` (`src/rtcm3e.c:817-885`), `encode_type1020`
//! (887-979), `encode_type1044` (1087-1154), `encode_type1045` (1156-1224),
//! `encode_type1046` (1226-1298) and `encode_type1042` (1300-1367). They write the record
//! that the encoder holds for its last satellite, as C writes `rtcm->nav.eph[ephsat-1]`
//! and `rtcm->nav.geph[prn-1]`. Each field is the record value divided by the scale of
//! the message and rounded with C `ROUND` (`floor(x+0.5)`, `src/rtcm3e.c:62`).
//!
//! A record that is not there, one of another satellite system and a table slot of another
//! satellite give an error, where C gives no frame (`src/rtcm3e.c:826-828`, `897-899`,
//! `1096-1098`, `1165-1167`, `1235-1237`, `1309-1311`).
//!
//! A field value that is not finite, or so large that the rounded value is outside the
//! integer of the field, gives an error. C casts such a value to an integer, which is
//! undefined there.
//!
//! The 1020 encoder writes the leap-year day number `NT` (11 bits) before the 2 bits `M`
//! (`src/rtcm3e.c:968-969`), and the bit `ln` from the bit 2 of the health, the bit that
//! `Cn_a` also reads (`929-930`), as C does.

use super::encoder::round_i64;
use crate::Error;
use crate::navmsg::bits::BitWriter;

/// The reason of the error for a value that the rounded field cannot hold.
const REASON_FIELD: &str = "ephemeris value is outside the field of the message";

/// C `setbitg` (`src/rtcm3e.c:90-94`): a sign bit, 1 for a negative value, then the
/// magnitude in `len - 1` bits.
pub(super) fn set_bitg(writer: &mut BitWriter, len: usize, value: i32) {
    writer.unsigned(1, u32::from(value < 0));
    writer.unsigned(len - 1, value.unsigned_abs());
}

/// C `sqrt` of the semi-major axis (`src/rtcm3e.c:832`). IEEE 754 rounds a square root
/// exactly, so the result is the same on every platform. This is the one place that needs
/// `std`; a build without it changes only this function.
fn sqrt(x: f64) -> f64 {
    x.sqrt()
}

/// C `ROUND` and `ROUND_U` (`src/rtcm3e.c:62-63`) of the fields of one message.
struct Rounder {
    number: u16,
}

impl Rounder {
    fn error(&self) -> Error {
        Error::Rtcm3 {
            number: self.number,
            reason: REASON_FIELD,
        }
    }

    /// `(int)floor(x+0.5)`.
    fn round(&self, x: f64) -> Result<i32, Error> {
        round_i64(x)
            .and_then(|value| i32::try_from(value).ok())
            .ok_or_else(|| self.error())
    }

    /// `(uint32_t)floor(x+0.5)`.
    fn round_u(&self, x: f64) -> Result<u32, Error> {
        round_i64(x)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| self.error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// C `setbitg` (`src/rtcm3e.c:92-93`): the sign bit, then the magnitude. Worked out by
    /// hand: -5 in 8 bits is 1 then 0000101 (0x85); 5 is 0x05; 100 in 11 bits is 0 then
    /// 0001100100, padded to 0x0C 0x80.
    #[test]
    fn set_bitg_writes_sign_and_magnitude() {
        for (len, value, bytes) in [
            (8, -5, vec![0x85]),
            (8, 5, vec![0x05]),
            (8, 0, vec![0x00]),
            (8, -127, vec![0xFF]),
            (11, 100, vec![0x0C, 0x80]),
            (11, -100, vec![0x8C, 0x80]),
        ] {
            let mut writer = BitWriter::new();
            set_bitg(&mut writer, len, value);
            assert_eq!(writer.into_bytes(), bytes, "{len} bits, {value}");
        }
    }

    /// The magnitude is cut to its width, as `setbitu` does: 129 in 8 bits keeps 7 bits.
    #[test]
    fn set_bitg_cuts_the_magnitude() {
        let mut writer = BitWriter::new();
        set_bitg(&mut writer, 8, 129);
        assert_eq!(writer.into_bytes(), vec![0x01]);
    }
}
