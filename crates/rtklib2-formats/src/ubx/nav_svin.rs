//! UBX-NAV-SVIN (0x01 0x3b, 3.15.21 of UBX-22008968 R01): how far the survey-in
//! of a base has come.
//!
//! The C reference does not decode it; the interface description is the only
//! source.
//!
//! # Layout (little-endian, 40 bytes)
//!
//! `version` U1 at 0, `iTOW` U4 at 4, `dur` U4 at 8, `meanX`, `meanY`, `meanZ` I4 at
//! 12, 16, 20 (cm), `meanXHP`, `meanYHP`, `meanZHP` I1 at 24, 25, 26 (0.1 mm),
//! `meanAcc` U4 at 28 (0.1 mm), `obs` U4 at 32, `valid` U1 at 36, `active` U1 at 37.
//! The other bytes are reserved and not read.
//!
//! ```
//! use rtklib2_formats::ubx::Message;
//! use rtklib2_formats::ubx::nav_svin::NavSvin;
//!
//! // 130 s passed, mean accuracy 6.2 m (62000 in units of 0.1 mm), in progress.
//! let mut payload = [0_u8; 40];
//! payload[8..12].copy_from_slice(&130_u32.to_le_bytes());
//! payload[28..32].copy_from_slice(&62_000_u32.to_le_bytes());
//! payload[37] = 1;
//! let svin = NavSvin::from_payload(&payload).unwrap();
//! assert_eq!((svin.duration_s, svin.mean_accuracy_m), (130, 6.2));
//! assert!(svin.active && !svin.valid);
//! ```

use super::Message;
use super::frame::Fields;
use crate::Error;

/// Class of UBX-NAV (3.15).
const CLASS_NAV: u8 = 0x01;

/// Length of the payload.
const LEN: usize = 40;

/// The only version that the document describes.
const VERSION_VALUE: u8 = 0;

// Byte offsets of the fields (3.15.21.1).
const VERSION_AT: usize = 0;
const ITOW_AT: usize = 4;
const DURATION_AT: usize = 8;
const MEAN_AT: [usize; 3] = [12, 16, 20];
const MEAN_HP_AT: [usize; 3] = [24, 25, 26];
const ACCURACY_AT: usize = 28;
const OBSERVATIONS_AT: usize = 32;
const VALID_AT: usize = 36;
const ACTIVE_AT: usize = 37;

/// Milliseconds in a second (unit of `iTOW`).
const MS_PER_S: f64 = 1e3;

/// Steps of 0.1 mm in one centimetre (the unit of `meanX` to that of `meanXHP`).
const HP_PER_CM: i64 = 100;

/// Steps of 0.1 mm in one metre (`meanXHP` and `meanAcc`).
const HP_PER_M: f64 = 1e4;

/// UBX-NAV-SVIN: the state of a survey-in.
///
/// The document describes only version `0x00`; another version is an error.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavSvin {
    /// GPS time of week of the epoch in milliseconds (`iTOW`).
    pub itow_ms: u32,
    /// GPS time of week of the epoch in seconds (`iTOW`).
    pub time_of_week_s: f64,
    /// Time that the survey has observed, s (`dur`).
    pub duration_s: u32,
    /// Mean position so far, ECEF X, Y, Z in metres (`meanX` * 0.01 m + `meanXHP` *
    /// 0.1 mm, and so on).
    pub mean_ecef_m: [f64; 3],
    /// Accuracy of the mean position, m (`meanAcc`, unit 0.1 mm).
    pub mean_accuracy_m: f64,
    /// Number of positions that went into the mean (`obs`).
    pub observations: u32,
    /// The surveyed position is valid (`valid` = 1).
    pub valid: bool,
    /// The survey is in progress (`active` = 1).
    pub active: bool,
}

impl Message for NavSvin {
    const CLASS: u8 = CLASS_NAV;
    const ID: u8 = 0x3b;
    const NAME: &'static str = "NAV-SVIN";

    fn from_payload(payload: &[u8]) -> Result<NavSvin, Error> {
        let f = Fields::new(Self::CLASS, Self::ID, payload);
        f.expect_len(LEN)?;
        if f.u1(VERSION_AT)? != VERSION_VALUE {
            return Err(f.error("unsupported message version"));
        }
        let mut mean_ecef_m = [0.0; 3];
        for (axis, mean) in mean_ecef_m.iter_mut().enumerate() {
            let steps =
                i64::from(f.i4(MEAN_AT[axis])?) * HP_PER_CM + i64::from(f.i1(MEAN_HP_AT[axis])?);
            *mean = steps as f64 / HP_PER_M;
        }
        let itow_ms = f.u4(ITOW_AT)?;
        Ok(NavSvin {
            itow_ms,
            time_of_week_s: f64::from(itow_ms) / MS_PER_S,
            duration_s: f.u4(DURATION_AT)?,
            mean_ecef_m,
            mean_accuracy_m: f64::from(f.u4(ACCURACY_AT)?) / HP_PER_M,
            observations: f.u4(OBSERVATIONS_AT)?,
            valid: f.u1(VALID_AT)? == 1,
            active: f.u1(ACTIVE_AT)? == 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Source of every byte below: the field table of 3.15.21.1 of UBX-22008968 R01,
    // built by hand. The expected values are the table values scaled by hand.

    /// Version 0, iTOW 372000 ms, dur 130 s, meanX 637838916 cm with HP 25, meanY
    /// -12345 cm with HP -99, meanZ 0 with HP -1, meanAcc 62000, obs 131,
    /// valid 0, active 1. Every reserved byte is 0xee.
    const PAYLOAD: [u8; 40] = [
        0x00, 0xee, 0xee, 0xee, // version, reserved
        0x20, 0xad, 0x05, 0x00, // iTOW 372000
        0x82, 0x00, 0x00, 0x00, // dur 130
        0x44, 0xa6, 0x04, 0x26, // meanX 637838916
        0xc7, 0xcf, 0xff, 0xff, // meanY -12345
        0x00, 0x00, 0x00, 0x00, // meanZ 0
        0x19, 0x9d, 0xff, 0xee, // HP 25, -99, -1, reserved
        0x30, 0xf2, 0x00, 0x00, // meanAcc 62000
        0x83, 0x00, 0x00, 0x00, // obs 131
        0x00, 0x01, 0xee, 0xee, // valid, active, reserved
    ];

    fn decode(payload: &[u8]) -> Result<NavSvin, Error> {
        NavSvin::from_payload(payload)
    }

    #[test]
    fn every_field_of_the_table_is_read() {
        let svin = decode(&PAYLOAD).unwrap();
        assert_eq!(svin.itow_ms, 372_000);
        assert_eq!(svin.time_of_week_s, 372.0);
        assert_eq!(svin.duration_s, 130);
        assert_eq!(svin.mean_ecef_m, [6_378_389.162_5, -123.459_9, -0.000_1]);
        assert_eq!(svin.mean_accuracy_m, 6.2);
        assert_eq!(svin.observations, 131);
        assert!(!svin.valid);
        assert!(svin.active);
    }

    /// `valid` and `active` are separate bytes; only the value 1 is true.
    #[test]
    fn the_flags_are_true_only_for_one() {
        for (valid, active) in [(1, 0), (2, 1), (0, 0), (1, 1)] {
            let mut payload = PAYLOAD;
            payload[36] = valid;
            payload[37] = active;
            let svin = decode(&payload).unwrap();
            assert_eq!((svin.valid, svin.active), (valid == 1, active == 1));
        }
    }

    #[test]
    fn another_length_or_version_is_an_error() {
        assert!(decode(&PAYLOAD[..39]).is_err());
        assert!(decode(&[PAYLOAD.as_slice(), &[0]].concat()).is_err());
        let mut other = PAYLOAD;
        other[0] = 1;
        assert!(decode(&other).is_err());
    }
}
