// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The encoders of the station messages 1005, 1006, 1007, 1008, 1033 and 1230.
//!
//! The encoders port `encode_type1005` (`src/rtcm3e.c:527-549`), `encode_type1006`
//! (551-580), `encode_type1007` (582-600), `encode_type1008` (602-627), `encode_type1033`
//! (981-1019) and `encode_type1230` (2619-2644). They write the station of the encoder as
//! C writes `rtcm->sta`.

use super::encoder::{floor_i64, round_i64};
use super::station::POSITION_STEP;
use crate::navmsg::bits::{BITS_38_HIGH, BITS_38_LOW, BITS_38_SCALE, BitWriter};

/// Largest antenna height in m that is written (`rtcm->sta.hgt<=6.5535`,
/// `src/rtcm3e.c:558`).
const HEIGHT_MAX: f64 = 6.5535;

/// Writes the 38-bit field of C `set38bits` (`src/rtcm3e.c:96-102`): the value divided by
/// 64 and floored as a 32-bit signed number, then the rest in 6 bits. The caller gives
/// `p/0.0001` and no rounding, as C does.
///
/// For a small negative value the rest is 64, which the 6 bits write as 0, so the field
/// holds -64 units: the C result, kept.
///
/// Gives `None` and writes nothing when the value is NaN or the high part does not fit 32
/// bits (the value is below -2^37 or 2^37 and above), where the C cast is undefined.
#[allow(dead_code)]
fn set_bits_38(writer: &mut BitWriter, value: f64) -> Option<()> {
    let high = i32::try_from(floor_i64(value / BITS_38_SCALE)?).ok()?;
    // C casts the rest, a value in 0 to 64, to `uint32_t`: the cast cuts toward 0.
    let low = (value - f64::from(high) * BITS_38_SCALE) as u32;
    writer.signed(BITS_38_HIGH, high);
    writer.unsigned(BITS_38_LOW, low);
    Some(())
}

/// The antenna height of message 1006 in units of 0.0001 m (`src/rtcm3e.c:558-563`): the
/// rounded height when it is in 0 to 6.5535 m, else 0 (also for NaN).
#[allow(dead_code)]
fn height_units(height: f64) -> u32 {
    if (0.0..=HEIGHT_MAX).contains(&height) {
        round_i64(height / POSITION_STEP).map_or(0, |units| units as u32)
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navmsg::bits::get_bits_38;

    /// The 38-bit field of the coordinate `p` (m), read back as C `getbits_38` reads it.
    fn field_of(p: f64) -> Option<f64> {
        let mut writer = BitWriter::new();
        set_bits_38(&mut writer, p / POSITION_STEP)?;
        assert_eq!(writer.pos(), 38);
        get_bits_38(&writer.into_bytes(), 0)
    }

    /// The limits of the field are +-2^37 = 137438953472 units, worked out by hand.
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

    /// C floors `p/0.0001`: 3404918.7259 gives a value just below 34049187259, so 34049187258;
    /// -3869297.51385 is -38692975138.5, so -38692975139.
    #[test]
    fn coordinate_is_divided_and_floored_as_in_c() {
        assert_eq!(field_of(3404918.7259), Some(34_049_187_258.0));
        assert_eq!(field_of(-3869297.51385), Some(-38_692_975_139.0));
        // high -1, rest 64 written as 0: -64 units
        assert_eq!(field_of(-1e-20), Some(-64.0));
        // high -1, rest 63 after rounding: -1 unit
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
        ] {
            assert_eq!(height_units(height), units, "{height}");
        }
    }
}
