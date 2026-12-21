// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The RTCM 3 encoder: its state and the dispatch of a message number to its encoder.
//!
//! The values of the constants of this module are RTKLIB-EX values, unless a doc says
//! otherwise.

use super::eph::{
    EphemerisTables, FNAV_CODE, TYPE_1019, TYPE_1020, TYPE_1042, TYPE_1044, TYPE_1045, TYPE_1046,
};
use super::frame::Rtcm3Frame;
use super::station::{
    STATION_ID_BITS, StationInfo, TYPE_1005, TYPE_1006, TYPE_1007, TYPE_1008, TYPE_1033, TYPE_1230,
};
use crate::Error;
use crate::navmsg::bits::BitWriter;
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris};
use rtklib2_core::sat::{Satellite, System};

/// Largest station id: the id has 12 bits.
const MAX_STATION_ID: u16 = (1 << STATION_ID_BITS) - 1;

/// The reason of the error of [`Rtcm3Encoder::set_station_id`]. This text is of this
/// crate.
const REASON_STATION_ID: &str = "station id is above 4095";

/// The reason of the error for a message number with no encoder. This text is of this
/// crate.
const REASON_NUMBER: &str = "no encoder for this message number";

/// The reason of the error of an ephemeris message with no record to write: the last
/// satellite is of another system or its table slot holds another satellite. This text is
/// of this crate.
pub(super) const REASON_EPHEMERIS: &str = "no ephemeris of the last satellite for this message";

/// Encodes RTCM 3 messages. It holds one state for encoding: the station id, the station
/// data and the last ephemeris records. It writes a message as a [`Rtcm3Frame`].
///
/// A new encoder has the station id 0 and [`StationInfo::default`]. The id of the encoder
/// is the one that is written; the field `station_id` of the station is not written. The
/// fields `itrf`, `delta_type` and `delta` of the station are not written either.
///
/// Message 1230 writes the alignment flag, 3 reserved bits 0, the signal mask 15 and the
/// four biases as bias / 0.02, rounded half up, in 16 bits; a bias outside the field is
/// written as -32768.
///
/// Messages 1007, 1008 and 1033 write each text as a count and its bytes, up to the first 0
/// byte and at most 31; a longer text is cut. The antenna setup id has 8 bits. Order in
/// 1008: descriptor, setup id, serial number. Order in 1033: descriptor, setup id, antenna
/// serial number, receiver type, version, serial number.
///
/// Messages 1005 and 1006 write each coordinate with `p / 0.0001` floored in 64-unit
/// words, with no rounding, so a coordinate can come out one unit (0.0001 m) below the
/// decimal value. The ITRF year is 0 and the indicators are GPS 1, GLONASS 1, Galileo 0,
/// reference station 0. Message 1006 adds the antenna height in units of 0.0001 m,
/// rounded, when it is 0 to 6.5535 m, else 0.
///
/// Messages 1019 (GPS), 1020 (GLONASS), 1042 (BeiDou), 1044 (QZSS), 1045 (Galileo F/NAV)
/// and 1046 (Galileo I/NAV) write the last record that
/// [`set_ephemeris`](Rtcm3Encoder::set_ephemeris) or
/// [`set_glonass_ephemeris`](Rtcm3Encoder::set_glonass_ephemeris) stored, for the satellite
/// of the last stored record. They give [`Error::Rtcm3`] where RTKLIB-EX writes no frame:
/// no record, or a satellite of another system.
///
/// Legacy messages 1001 to 1004 encode GPS/SBAS; 1009 to 1012 encode GLONASS. They read
/// exact source slots 0 and 1 and keep the first 31 eligible records in source order,
/// without splitting. Unknown GLONASS channels are skipped before count and history
/// updates. Every kind updates both lock slots, including L1-only kinds; MSM phase offsets
/// and IODS stay unchanged.
///
/// MSM1 to MSM7 encode GPS, GLONASS, Galileo, QZSS and BeiDou observations. Call
/// [`Self::set_observations`] with final source slots, then [`Self::encode`] for one
/// frame (satellite-mask count times signal-mask count at most 64), or
/// [`Self::encode_msm`] for complete source-order split. No input gives an error;
/// stored empty epoch writes an empty MSM. Every kind updates phase and lock history,
/// including MSM1. History follows satellite and original source slot, across epochs,
/// code changes, station changes and message kinds. Clones have independent history.
/// Positioning code selection never filters encoder input. No clock is read.
///
/// Observation time fields inherit known difference K4 of
/// [`rtklib2_core::time::Time::to_gps_week`], including times before the GPS epoch.
///
/// ```
/// use rtklib2_core::coord::EcefPosition;
/// use rtklib2_formats::rtcm3::{Rtcm3Encoder, StationInfo};
///
/// let mut station = StationInfo::default();
/// station.position = EcefPosition::from_raw([-3869297.5138, 3436571.3345, 3717369.3703]);
/// let mut encoder = Rtcm3Encoder::new();
/// encoder.set_station(station);
/// encoder.set_station_id(611).unwrap();
/// let frame = encoder.encode(1005, false).unwrap();
/// assert_eq!(frame.to_bytes().len(), 25);
/// ```
///
/// Caller-built observation example with declared source slot 0. Decoder epochs already
/// supply source slots; a signal code alone does not identify a slot.
///
/// ```
/// use rtklib2_core::obs::{ObsEpoch, SatObs, SignalObs};
/// use rtklib2_core::signal::Code;
/// use rtklib2_core::time::Time;
/// use rtklib2_formats::rtcm3::Rtcm3Encoder;
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let signal = SignalObs {
///     code: Code::L1C, source_slot: Some(0), pseudorange: Some(21_000_000.0),
///     phase: None, doppler: None, snr: Some(45.0), lli: 0,
/// };
/// let epoch = ObsEpoch {
///     time: Time::from_gps_week(2400, 1000.0)?,
///     satellites: vec![SatObs { satellite: "G01".parse()?, signals: vec![signal] }],
///     code_selection: None,
/// };
/// let mut encoder = Rtcm3Encoder::new();
/// encoder.set_observations(epoch)?;
/// let frame = encoder.encode(1004, false)?;
/// let bytes = frame.to_bytes();
/// assert_eq!(frame.number(), 1004);
/// assert!(!bytes.is_empty());
/// # Ok(())
/// # }
/// ```
///
/// Known differences from RTKLIB-EX:
///
/// - KD-RW1: [`set_station_id`](Rtcm3Encoder::set_station_id) gives [`Error::Rtcm3`] for an
///   id above 4095. RTKLIB-EX writes the low 12 bits of the id.
/// - KD-RW2: messages 1005 and 1006 give [`Error::Rtcm3`] when a coordinate is not finite
///   or `coordinate / 0.0001` is outside the 38-bit field (below -2^37, or 2^37 and above).
///   RTKLIB-EX converts the 64-unit word value to a 32-bit integer there, which is
///   undefined.
/// - KD-RW3: a GLONASS code-phase bias that is NaN, infinite or so large that its rounded
///   value is outside the 32-bit integer range is written as -32768 (invalid). RTKLIB-EX
///   rounds such a value with an undefined cast, so its value depends on compiler and CPU.
/// - KD-RW4: a new encoder has the GLONASS alignment flag off and the four biases 0
///   ([`StationInfo::default`]). RTKLIB-EX sets neither, so its 1230 before any station
///   data writes what the memory holds.
/// - KD-RW5: no count per message number. Of the RTKLIB-EX programs, `rnx2rtcm` prints it.
/// - KD-RW6: a text is written as its UTF-8 bytes. Where `Rtcm3Decoder` read bytes that are
///   not UTF-8, the text holds U+FFFD (KD-RC3 of `rtklib2_formats::rtcm3::StationInfo`):
///   one mark for each bad sequence of 1 to 3 bytes. Each mark is written as the 3 bytes EF
///   BF BD, so the bytes differ from RTKLIB-EX and the count can grow; a text that grows
///   above 31 bytes loses its end. RTKLIB-EX writes the bytes as they were decoded (1008
///   and 1033 alike).
/// - KD-RW7: an ephemeris value that is NaN or infinite, or whose rounded value does not
///   fit the 32-bit integer of RTKLIB-EX (signed, and unsigned for `e` and the square root
///   of `a`), gives [`Error::Rtcm3`] and no frame. RTKLIB-EX casts such a value; the
///   result of that cast is undefined. A value that fits the integer but not its field is
///   written as RTKLIB-EX writes it: the low bits of the field, and in a signed field the
///   sign bit of the value. A week or a GLONASS channel so near the `i32` limits that the
///   integer arithmetic of RTKLIB-EX overflows (undefined there) keeps the low bits of the
///   exact result.
/// - KD-RW8: message 1020 writes the bit `ln` (third string) from the bit 3 of the health
///   `svh`, the bit where [`Rtcm3Decoder`](super::Rtcm3Decoder) puts it, so a decoded
///   record is written back with its own `ln`. RTKLIB-EX writes `ln` from the bit 2, the
///   bit of `Cn_a`: a record with `Cn_a` 1 gives `ln` 1, and the `ln` of the record is
///   lost.
/// - KD-RW9: all valid active cells through 64 keep measurements, metadata and phase/lock
///   history. RTKLIB-EX assigns one-based cell IDs but skips ID 64: its values become
///   invalid, metadata may be uninitialized, and later epochs miss its state update. Rust
///   processes cell 64 with the same rules as cells 1–63. Rectangle width above 64 still
///   requires split; sparse width 64 is distinct.
/// - KD-RW10: nonfinite observation values are missing. In MSM, a rounded value outside
///   32-bit integer is missing too; the casts of RTKLIB-EX are undefined. Legacy casts
///   outside the 32-bit integer give [`Error::Rtcm3`] with no frame or history change. In
///   MSM, a phase-offset reset with zero wavelength keeps offset zero, resets lock and
///   writes invalid fine phase; RTKLIB-EX divides zero by zero there. GLONASS channel
///   addition uses wide integers for defined low field bits, as KD-RW7 does.
/// - KD-RW11: an MSM source slot with no usable carrier phase or wavelength contributes no
///   fine phase. RTKLIB-EX subtracts retained offset from a zero residual even for missing
///   phase, which can write a phase without a source measurement. Other slots mapped to the
///   same cell keep their valid contributions. Offset, slip, lock and half-cycle rules stay
///   unchanged, including updates on missing input and MSM1. A measured zero residual still
///   subtracts offset; a zero final value still writes invalid phase.
/// - KD-RW12: a fine phase-range rate of MSM5 and MSM7 that rounds to +-16384 units of
///   0.0001 m/s is written as +-16383. RTKLIB-EX writes bits that read back as the invalid
///   mark, and the Doppler is lost. Error at most 0.0001 m/s. A rate above 1.6384 m/s in
///   size, or 0, stays invalid.
/// - KD-RW13: a signal strength above the largest value of its field (63 dB-Hz in MSM4 and
///   MSM5, 63.9375 dB-Hz in MSM6 and MSM7, 63.75 dB-Hz in 1002, 1004, 1010 and 1012) is
///   written as that value, and one that rounds below zero as 0 (not computed). RTKLIB-EX
///   writes the low bits of the rounded value, so 64 dB-Hz reads back as 0 (not computed)
///   and 65 dB-Hz as 1 dB-Hz in MSM4, and a value that rounds to one step below zero
///   reads back as the largest value. A value whose rounding does not fit `i32` keeps
///   KD-RW10.
/// - KD-RW14: in 1001 to 1004 and 1009 to 1012, the phase minus the L1 pseudorange is
///   folded into 1500 cycles as in RTKLIB-EX. A result that would round to the invalid
///   mark or below the 20-bit field gets 1500 cycles more. RTKLIB-EX writes the low bits
///   of such a value, so a decoder reads the phase 262.144 m too high, or 524.288 m for a
///   result below about -2147 cycles on GPS L2 or -2179 on GLONASS G2 (up to whole steps
///   of 1500 cycles), which is not a whole number of cycles, or reads no phase where the
///   written bits are the mark. A result that fits the field is written as in RTKLIB-EX.
#[derive(Clone, Debug, Default)]
pub struct Rtcm3Encoder {
    /// The station id: 0 to 4095.
    pub(super) station_id: u16,
    /// The station data.
    pub(super) station: StationInfo,
    /// The last ephemeris of each satellite.
    pub(super) ephemerides: EphemerisTables,
    /// The satellite of the last stored ephemeris.
    pub(super) ephemeris_satellite: Option<Satellite>,
    /// Current observations and shared observation encoder state.
    pub(super) observations: super::obs_encode::ObservationEncoder,
}

impl Rtcm3Encoder {
    /// Makes an encoder with station id 0 and an empty station.
    pub fn new() -> Rtcm3Encoder {
        Rtcm3Encoder::default()
    }

    /// Sets the station id that the messages carry.
    ///
    /// Gives [`Error::Rtcm3`] with number 0 when `id` is above 4095 (KD-RW1).
    pub fn set_station_id(&mut self, id: u16) -> Result<(), Error> {
        if id > MAX_STATION_ID {
            return Err(Error::Rtcm3 {
                number: 0,
                reason: REASON_STATION_ID,
            });
        }
        self.station_id = id;
        Ok(())
    }

    /// The station id that the messages carry.
    pub fn station_id(&self) -> u16 {
        self.station_id
    }

    /// Sets the station data.
    pub fn set_station(&mut self, station: StationInfo) {
        self.station = station;
    }

    /// The station data.
    pub fn station(&self) -> &StationInfo {
        &self.station
    }

    /// Stores a Kepler ephemeris and makes its satellite the one that the ephemeris
    /// messages write.
    ///
    /// A Galileo record whose `code` has the F/NAV bit (bit 1 or bit 8) goes to the table
    /// of message 1045, any other to the table of message 1046.
    ///
    /// The record of the other Galileo message of that satellite stays, as the stream
    /// server of RTKLIB-EX keeps it; the RTKLIB-EX program `rnx2rtcm` clears it.
    pub fn set_ephemeris(&mut self, ephemeris: Ephemeris) {
        let satellite = ephemeris.satellite;
        let fnav = satellite.system() == System::Galileo && ephemeris.code & FNAV_CODE != 0;
        self.ephemerides.put_kepler(ephemeris, fnav);
        self.ephemeris_satellite = Some(satellite);
    }

    /// Stores a GLONASS ephemeris and makes its satellite the one that the ephemeris
    /// messages write.
    ///
    /// A record of a satellite of another system is ignored and the encoder does not
    /// change, as the RTKLIB-EX program `rnx2rtcm` skips it.
    pub fn set_glonass_ephemeris(&mut self, ephemeris: GlonassEphemeris) {
        if ephemeris.satellite.system() != System::Glonass {
            return;
        }
        self.ephemeris_satellite = Some(ephemeris.satellite);
        self.ephemerides.put_glonass(ephemeris);
    }

    /// Encodes the message `number` from the state of the encoder and makes its frame
    ///
    /// `sync` is the multiple message bit of observation messages: true means another
    /// requested observation message follows. Station and ephemeris messages do not write
    /// it.
    ///
    /// Gives [`Error::Rtcm3`] for a number with no encoder, for an ephemeris message with no
    /// record to write or with a value of KD-RW7, for a station position that messages 1005
    /// and 1006 cannot write (KD-RW2), for absent observation input or undefined legacy
    /// casts (KD-RW10), and for a payload above 1023 bytes. Errors keep observation
    /// input and history unchanged; a stored empty epoch writes an empty header.
    pub fn encode(&mut self, number: u16, sync: bool) -> Result<Rtcm3Frame, Error> {
        if super::legacy_encode::message(number).is_some() {
            return self.encode_legacy(number, sync);
        }
        if super::msm_encode::message(number).is_some() {
            return self.encode_msm_single(number, sync);
        }
        // The station and ephemeris encoders use `sync` only for a trace in RTKLIB-EX; here
        // they ignore it.
        let mut writer = BitWriter::new();
        match number {
            TYPE_1005 => self.encode_1005(&mut writer)?,
            TYPE_1006 => self.encode_1006(&mut writer)?,
            TYPE_1007 => self.encode_1007(&mut writer),
            TYPE_1008 => self.encode_1008(&mut writer),
            TYPE_1033 => self.encode_1033(&mut writer),
            TYPE_1230 => self.encode_1230(&mut writer),
            TYPE_1019 => self.encode_1019(&mut writer)?,
            TYPE_1044 => self.encode_1044(&mut writer)?,
            TYPE_1020 => self.encode_1020(&mut writer)?,
            TYPE_1042 => self.encode_1042(&mut writer)?,
            TYPE_1045 => self.encode_1045(&mut writer)?,
            TYPE_1046 => self.encode_1046(&mut writer)?,
            _ => {
                return Err(Error::Rtcm3 {
                    number,
                    reason: REASON_NUMBER,
                });
            }
        }
        Rtcm3Frame::from_payload(&writer.into_bytes())
    }
}

/// 2^63: `i64` values lie in `-2^63 <= x < 2^63`. Own value of this crate, not from
/// RTKLIB-EX.
const I64_LIMIT: f64 = 9_223_372_036_854_775_808.0;

/// The floor of `x` as an integer. `f64::floor` is not in `core`, so the cast, which cuts
/// toward 0, is corrected for a negative value with a fraction. The result is exact.
///
/// Gives `None` for NaN and for a value outside the `i64` range, where the cast of
/// RTKLIB-EX is undefined (known differences KD-RW2, KD-RW3, KD-RW7 and KD-RW10 of the
/// documentation of `Rtcm3Encoder`).
pub(super) fn floor_i64(x: f64) -> Option<i64> {
    if !(-I64_LIMIT..I64_LIMIT).contains(&x) {
        return None;
    }
    let cut = x as i64;
    Some(if (cut as f64) > x { cut - 1 } else { cut })
}

/// The rounding of `x` before the cast to an integer: `floor(x + 0.5)`.
pub(super) fn round_i64(x: f64) -> Option<i64> {
    floor_i64(x + 0.5)
}

#[cfg(test)]
mod tests {
    //! Source of the expected rules: the RTKLIB-EX source (read), unless a test names
    //! another source.

    use super::*;

    /// A new encoder has id 0. Known difference KD-RW4 of the documentation of
    /// `Rtcm3Encoder`: it has the default station (GLONASS flag off, biases 0), where
    /// RTKLIB-EX sets neither; the id 0 is not part of the difference. Expected values
    /// follow rtklib2's rule.
    #[test]
    fn new_encoder_has_the_default_state() {
        let encoder = Rtcm3Encoder::new();
        assert_eq!(encoder.station_id(), 0);
        assert_eq!(*encoder.station(), StationInfo::default());
    }

    /// Known difference KD-RW1 of the documentation of `Rtcm3Encoder`: 4095 is the largest
    /// id (12 bits); 4096 is an error and keeps the old id, where RTKLIB-EX writes the low
    /// 12 bits. Expected values follow rtklib2's rule.
    #[test]
    fn station_id_is_at_most_12_bits() {
        let mut encoder = Rtcm3Encoder::new();
        assert!(encoder.set_station_id(4095).is_ok());
        assert_eq!(encoder.station_id(), 4095);
        match encoder.set_station_id(4096) {
            Err(Error::Rtcm3 { number: 0, reason }) => {
                assert_eq!(reason, "station id is above 4095");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(encoder.station_id(), 4095);
        assert!(encoder.set_station_id(u16::MAX).is_err());
        assert!(encoder.set_station_id(0).is_ok());
        assert_eq!(encoder.station_id(), 0);
    }

    /// Number 0 and 4073 have no encoder here. RTKLIB-EX gives no frame (its encoder
    /// returns 0) for a number with no encoder, and 4073 is a stub there; this crate gives
    /// `Error::Rtcm3`. Expected values follow rtklib2's rule.
    #[test]
    fn number_with_no_encoder_is_an_error() {
        let mut encoder = Rtcm3Encoder::new();
        for number in [0, 4073] {
            match encoder.encode(number, false) {
                Err(Error::Rtcm3 {
                    number: found,
                    reason,
                }) => {
                    assert_eq!(found, number);
                    assert_eq!(reason, "no encoder for this message number");
                }
                other => panic!("{number}: {other:?}"),
            }
        }
    }

    /// The floor and the integer cast, worked out by hand. NaN, infinity and 2^63 give
    /// `None`, where the cast of RTKLIB-EX is undefined (known differences KD-RW2, KD-RW3,
    /// KD-RW7 and KD-RW10 of the documentation of `Rtcm3Encoder`); expected values follow
    /// the rule of rtklib2 for those cases.
    #[test]
    fn floor_is_exact_and_total() {
        for (x, floor) in [(2.5, 2), (-2.5, -3), (-0.0, 0), (-1e-300, -1), (3.0, 3)] {
            assert_eq!(floor_i64(x), Some(floor), "{x}");
        }
        assert_eq!(floor_i64(-9_223_372_036_854_775_808.0), Some(i64::MIN));
        assert_eq!(floor_i64(9_223_372_036_854_775_808.0), None);
        for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(floor_i64(x), None);
        }
    }

    /// The rounding `floor(x + 0.5)`: halves go up. NaN gives `None`, where the cast of
    /// RTKLIB-EX is undefined (known differences KD-RW2, KD-RW3, KD-RW7 and KD-RW10 of
    /// the documentation of `Rtcm3Encoder`); the expected value follows the rule of rtklib2.
    #[test]
    fn round_goes_up_on_halves() {
        assert_eq!(round_i64(2.5), Some(3));
        assert_eq!(round_i64(-2.5), Some(-2));
        for (x, units) in [(0.5, 1), (-0.5, 0), (1.5, 2), (-1.5, -1), (-0.4, 0)] {
            assert_eq!(round_i64(x), Some(units), "{x}");
        }
        // 0.49999999999999994 + 0.5 is exactly 1.0 in IEEE 754, so the result is 1.
        assert_eq!(round_i64(0.499_999_999_999_999_94), Some(1));
        assert_eq!(round_i64(f64::NAN), None);
    }
}
