//! UBX-CFG-VALSET, UBX-CFG-VALGET, UBX-CFG-VALDEL and UBX-CFG-RST, and a waiter for
//! the answer of the receiver.
//!
//! Section numbers are sections of UBX-22008968 R01.
//!
//! A u-blox F9 receiver keeps its configuration as items (6.1, 6.2): a Key ID
//! ([`KeyId`]) and a value ([`RawValue`]). The builders [`valset`], [`valget`] and
//! [`valdel`] make the frames; [`ValGet`] reads the answer of a VALGET poll; [`reset`]
//! makes a UBX-CFG-RST. The module does no input or output: the caller sends the
//! bytes of [`Frame::to_bytes`] and gives the received frames to an [`AckWaiter`].
//!
//! Only the messages of version 0 are used: no transactions (6.6). The caller sends at
//! most 64 items in one message and has one message open at a time. The reason is that
//! an UBX-ACK-ACK or UBX-ACK-NAK names only the class and the id of the message (3.9),
//! not the message itself, so with two open messages of the same kind the caller could
//! not tell which one was answered.
//!
//! Layers (6.3): RAM acts at once and is lost at power off; BBR and Flash are loaded
//! into RAM after a restart; BBR is kept over a power cycle only while a battery
//! backup supply is present during the off period; Default is read only. The receiver
//! builds the RAM layer from the lower layers only when the processor leaves reset (6.7).
//!
//! ```
//! use rtklib2_formats::ubx::cfg::{Layers, keys, valset};
//!
//! // Switch GPS off in the RAM layer. UBX-CFG-VALSET (3.10.26).
//! let off = keys::SIGNAL_GPS_ENA.raw_from_bool(false).unwrap();
//! let ram = Layers { ram: true, ..Layers::default() };
//! let frame = valset(ram, &[(keys::SIGNAL_GPS_ENA.id, off)]).unwrap();
//! assert_eq!((frame.class(), frame.id()), (0x06, 0x8a));
//! assert_eq!(frame.payload(), [0x00, 0x01, 0x00, 0x00, 0x1f, 0x00, 0x31, 0x10, 0x00]);
//! ```

use core::time::Duration;

use super::ack::{AckAck, AckNak};
use super::frame::{Fields, PayloadWriter};
use super::{Frame, MAX_PAYLOAD, Message};
use crate::Error;

pub mod keys;

/// Class of the UBX-CFG messages (3.10).
const CLASS_CFG: u8 = 0x06;

/// Id of UBX-CFG-RST (3.10.19).
const ID_RST: u8 = 0x04;

/// Id of UBX-CFG-VALGET (3.10.25).
const ID_VALGET: u8 = 0x8b;

/// Id of UBX-CFG-VALSET (3.10.26).
const ID_VALSET: u8 = 0x8a;

/// Id of UBX-CFG-VALDEL (3.10.24).
const ID_VALDEL: u8 = 0x8c;

/// Largest number of items or keys in one message (3.10.24, 3.10.25, 3.10.26).
pub const MAX_ITEMS: usize = 64;

/// Version of the messages that this module builds (3.10.24, 3.10.25, 3.10.26: "0x00
/// for this version").
const VERSION_REQUEST: u8 = 0x00;

/// Version of the UBX-CFG-VALGET answer (3.10.25.2: "0x01 for this version").
const VERSION_ANSWER: u8 = 0x01;

/// Byte offset of `version` in the payload of the three messages (3.10.24 to 3.10.26).
const VERSION_AT: usize = 0;

/// Byte offset of `layer` of the VALGET answer (3.10.25.2).
const LAYER_AT: usize = 1;

/// Byte offset of `position` of the VALGET answer (3.10.25.2).
const POSITION_AT: usize = 2;

/// Size of the payload before the configuration data: version, layer or layers, and
/// two bytes (reserved or `position`) (3.10.24 to 3.10.26).
const DATA_AT: usize = 4;

/// The two reserved bytes of VALSET and VALDEL (3.10.24, 3.10.26: `reserved0`).
const RESERVED: [u8; 2] = [0x00, 0x00];

/// Bit of the RAM layer in the `layers` field of VALSET (3.10.26.1).
const LAYER_RAM_BIT: u8 = 1 << 0;

/// Bit of the BBR layer in the `layers` field of VALSET and VALDEL (3.10.26.1,
/// 3.10.24.1).
const LAYER_BBR_BIT: u8 = 1 << 1;

/// Bit of the Flash layer in the `layers` field of VALSET and VALDEL (3.10.26.1,
/// 3.10.24.1).
const LAYER_FLASH_BIT: u8 = 1 << 2;

/// Value of `layer` of VALGET for the RAM layer (3.10.25.1).
const GET_LAYER_RAM: u8 = 0;

/// Value of `layer` of VALGET for the BBR layer (3.10.25.1).
const GET_LAYER_BBR: u8 = 1;

/// Value of `layer` of VALGET for the Flash layer (3.10.25.1).
const GET_LAYER_FLASH: u8 = 2;

/// Value of `layer` of VALGET for the Default layer (3.10.25.1).
const GET_LAYER_DEFAULT: u8 = 7;

/// Shift of the three size bits (bits 30 to 28) of a Key ID (6.2).
const KEY_SIZE_SHIFT: u32 = 28;

/// Mask of the size bits after the shift (6.2: three bits).
const KEY_SIZE_MASK: u32 = 0x7;

/// Shift of the eight group bits (bits 23 to 16) of a Key ID (6.2).
const KEY_GROUP_SHIFT: u32 = 16;

/// Mask of the item bits (bits 11 to 0) of a Key ID (6.2).
const KEY_ITEM_MASK: u32 = 0x0fff;

/// Group number of the CFG-SIGNAL items: bits 23 to 16 of `0x1031001f` and the other
/// keys of 6.9.23.
const GROUP_SIGNAL: u8 = 0x31;

/// Smallest value of the largest difference between the scaled value and the nearest
/// raw integer that [`KeyInfo::raw_from_number`] accepts, in raw units. Own choice,
/// `untested`: it only has to be above the rounding error of `value / scale` for small
/// raw values and far below 0.5.
const RAW_ROUND_TOLERANCE: f64 = 1e-6;

/// Factor of the relative part of the tolerance, in units of `f64::EPSILON` times the
/// size of the scaled value: the error of `value / scale` is about half of that unit
/// per operation, so 4 covers the division with a margin. Own choice, `untested`. It is
/// used only when the key has a scale (`scale` is `Some`).
const RAW_ROUND_RELATIVE: f64 = 4.0;

/// Size of a Key ID in bytes (6.2: a Key ID is a 32-bit integer; 6.5: the key comes
/// before the value in a configuration data pair).
const KEY_LEN: usize = 4;

/// Bits in a byte, for the width of a value.
const BITS_PER_BYTE: u32 = 8;

/// 2 to the power 64 as `f64`: the first value that no 64-bit integer holds.
const TWO_POW_64: f64 = 18_446_744_073_709_551_616.0;

/// Field `navBbrMask` of UBX-CFG-RST (3.10.19): hot start, no BBR section is cleared.
pub const HOT_START: u16 = 0x0000;

/// Field `navBbrMask` of UBX-CFG-RST (3.10.19): warm start.
pub const WARM_START: u16 = 0x0001;

/// Field `navBbrMask` of UBX-CFG-RST (3.10.19): cold start, every BBR section is
/// cleared.
pub const COLD_START: u16 = 0xffff;

/// How long the receiver needs after an UBX-ACK-ACK of a write of a CFG-SIGNAL item
/// before it takes the next command: "wait first for the acknowledgement from the
/// receiver and then 0.5 seconds" (6.9.23).
pub const SIGNAL_SETTLE: Duration = Duration::from_millis(500);

/// A start value for the timeout of an [`AckWaiter`]: 2 s. 3.9.1 says that the receiver
/// answers "as soon as possible but at least within one second" after it has read the
/// message; the second second is for the USB path. `untested` on a receiver.
pub const DEFAULT_ACK_TIMEOUT: Duration = Duration::from_secs(2);

/// An error of a message of this module.
fn error(id: u8, reason: &'static str) -> Error {
    Error::Ubx {
        class: CLASS_CFG,
        id,
        reason,
    }
}

/// The storage size of a configuration value (6.2, bits 30 to 28 of the Key ID).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValueSize {
    /// Code 0x01: one bit. It is stored in one byte and only the least significant bit
    /// is used.
    Bit,
    /// Code 0x02: one byte.
    One,
    /// Code 0x03: two bytes.
    Two,
    /// Code 0x04: four bytes.
    Four,
    /// Code 0x05: eight bytes.
    Eight,
}

impl ValueSize {
    /// The size from the three size bits of a Key ID. `None` for 0 and for 6 and 7,
    /// which 6.2 does not define.
    fn from_code(code: u32) -> Option<ValueSize> {
        match code {
            0x01 => Some(ValueSize::Bit),
            0x02 => Some(ValueSize::One),
            0x03 => Some(ValueSize::Two),
            0x04 => Some(ValueSize::Four),
            0x05 => Some(ValueSize::Eight),
            _ => None,
        }
    }

    /// The number of bytes that the value takes in the configuration data (6.5).
    pub const fn bytes(self) -> usize {
        match self {
            ValueSize::Bit | ValueSize::One => 1,
            ValueSize::Two => 2,
            ValueSize::Four => 4,
            ValueSize::Eight => 8,
        }
    }

    /// The largest value of [`RawValue::bits`] of this size.
    const fn max_bits(self) -> u64 {
        match self {
            ValueSize::Bit => 1,
            ValueSize::One => u8::MAX as u64,
            ValueSize::Two => u16::MAX as u64,
            ValueSize::Four => u32::MAX as u64,
            ValueSize::Eight => u64::MAX,
        }
    }
}

/// A Key ID of a configuration item (6.2).
///
/// Bits 30 to 28 are the storage size of the value, bits 23 to 16 the group and bits 11
/// to 0 the item inside the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyId(u32);

impl KeyId {
    /// The Key ID with this 32-bit value, for example `0x20110021`.
    pub const fn new(value: u32) -> KeyId {
        KeyId(value)
    }

    /// The 32-bit value.
    pub const fn value(self) -> u32 {
        self.0
    }

    /// The storage size of the value, or `None` when the size bits are not 1 to 5.
    pub fn size(self) -> Option<ValueSize> {
        ValueSize::from_code((self.0 >> KEY_SIZE_SHIFT) & KEY_SIZE_MASK)
    }

    /// The group number (bits 23 to 16).
    pub fn group(self) -> u8 {
        // The mask keeps the group in one byte.
        ((self.0 >> KEY_GROUP_SHIFT) & u32::from(u8::MAX)) as u8
    }

    /// The item number inside the group (bits 11 to 0).
    pub fn item(self) -> u16 {
        // The mask keeps the item in 12 bits.
        (self.0 & KEY_ITEM_MASK) as u16
    }
}

/// A configuration value as it is stored in the configuration data (6.5): the
/// little-endian bytes of the value, held in an integer and checked against the size.
///
/// A floating-point value (R4, R8) is held as its IEEE 754 bit pattern and a signed
/// value as its two's complement bit pattern. [`KeyInfo`] converts to and from numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawValue {
    size: ValueSize,
    bits: u64,
}

impl RawValue {
    /// Makes a value. Returns [`Error::Ubx`] when `bits` does not fit the size: for
    /// [`ValueSize::Bit`] only 0 and 1 fit.
    pub fn new(size: ValueSize, bits: u64) -> Result<RawValue, Error> {
        if bits > size.max_bits() {
            return Err(error(ID_VALSET, "value does not fit its size"));
        }
        Ok(RawValue { size, bits })
    }

    /// The storage size.
    pub fn size(&self) -> ValueSize {
        self.size
    }

    /// The bit pattern of the value.
    pub fn bits(&self) -> u64 {
        self.bits
    }

    /// Writes the value as little-endian bytes (6.5).
    fn put(&self, out: &mut PayloadWriter) {
        // `new` keeps `bits` inside the size, so the casts lose nothing.
        match self.size {
            ValueSize::Bit | ValueSize::One => out.put_u1(self.bits as u8),
            ValueSize::Two => out.put_u2(self.bits as u16),
            ValueSize::Four => out.put_u4(self.bits as u32),
            ValueSize::Eight => out.put_u8(self.bits),
        };
    }

    /// Reads a value of `size` at `offset`. A bit is read as the least significant bit
    /// of its byte (6.2).
    fn read(fields: &Fields<'_>, offset: usize, size: ValueSize) -> Result<RawValue, Error> {
        let bits = match size {
            ValueSize::Bit => u64::from(fields.u1(offset)? & 1),
            ValueSize::One => u64::from(fields.u1(offset)?),
            ValueSize::Two => u64::from(fields.u2(offset)?),
            ValueSize::Four => u64::from(fields.u4(offset)?),
            ValueSize::Eight => fields.u8(offset)?,
        };
        Ok(RawValue { size, bits })
    }
}

/// The type of a configuration item (6.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    /// Boolean, stored as one bit.
    L,
    /// Unsigned, 1 byte.
    U1,
    /// Signed, 1 byte.
    I1,
    /// Enumeration, 1 byte.
    E1,
    /// Bit field, 1 byte.
    X1,
    /// Unsigned, 2 bytes.
    U2,
    /// Signed, 2 bytes.
    I2,
    /// Enumeration, 2 bytes.
    E2,
    /// Bit field, 2 bytes.
    X2,
    /// Unsigned, 4 bytes.
    U4,
    /// Signed, 4 bytes.
    I4,
    /// Enumeration, 4 bytes.
    E4,
    /// Bit field, 4 bytes.
    X4,
    /// IEEE 754 single, 4 bytes.
    R4,
    /// Unsigned, 8 bytes.
    U8,
    /// Signed, 8 bytes.
    I8,
    /// Bit field, 8 bytes.
    X8,
    /// IEEE 754 double, 8 bytes.
    R8,
}

impl ValueKind {
    /// The storage size of this type (6.2).
    pub const fn size(self) -> ValueSize {
        match self {
            ValueKind::L => ValueSize::Bit,
            ValueKind::U1 | ValueKind::I1 | ValueKind::E1 | ValueKind::X1 => ValueSize::One,
            ValueKind::U2 | ValueKind::I2 | ValueKind::E2 | ValueKind::X2 => ValueSize::Two,
            ValueKind::U4 | ValueKind::I4 | ValueKind::E4 | ValueKind::X4 | ValueKind::R4 => {
                ValueSize::Four
            }
            ValueKind::U8 | ValueKind::I8 | ValueKind::X8 | ValueKind::R8 => ValueSize::Eight,
        }
    }

    /// `Some(signed)` for an integer type, `None` for L, R4 and R8.
    fn integer_sign(self) -> Option<bool> {
        match self {
            ValueKind::L | ValueKind::R4 | ValueKind::R8 => None,
            ValueKind::I1 | ValueKind::I2 | ValueKind::I4 | ValueKind::I8 => Some(true),
            _ => Some(false),
        }
    }
}

/// A configuration item that the library knows: name, Key ID, type, scale and unit as
/// the tables of 6.9 give them. The items of the GUI are in [`keys`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyInfo {
    /// The key name, for example `CFG-RATE-MEAS`.
    pub name: &'static str,
    /// The Key ID.
    pub id: KeyId,
    /// The type of the value.
    pub kind: ValueKind,
    /// The scale of the table: the number is the raw integer times the scale.
    pub scale: Option<f64>,
    /// The unit of the number, for example `s`.
    pub unit: Option<&'static str>,
}

impl KeyInfo {
    /// The raw value of a boolean (type L). Returns [`Error::Ubx`] for another type.
    pub fn raw_from_bool(&self, value: bool) -> Result<RawValue, Error> {
        if self.kind != ValueKind::L {
            return Err(error(ID_VALSET, "the key is not of type L"));
        }
        RawValue::new(ValueSize::Bit, u64::from(value))
    }

    /// The boolean of a raw value (type L). Returns [`Error::Ubx`] for another type or
    /// a value of another size.
    pub fn to_bool(&self, raw: RawValue) -> Result<bool, Error> {
        if self.kind != ValueKind::L {
            return Err(error(ID_VALGET, "the key is not of type L"));
        }
        if raw.size != ValueSize::Bit {
            return Err(error(ID_VALGET, "the value has another size than the type"));
        }
        Ok(raw.bits == 1)
    }

    /// The raw value of a number in the unit of the key: `value / scale`, rounded to the
    /// nearest integer for an integer type.
    ///
    /// Returns [`Error::Ubx`] for type L, for a number that is not finite, for an
    /// integer type when the scaled number is not an integer or does not fit the type,
    /// and for R4 when the result is not a finite `f32`. "Is an integer" means: the
    /// distance to the nearest integer is at most the larger of a millionth of a raw
    /// unit and 4 times `f64::EPSILON` of the size of the scaled number (a start value,
    /// `untested`), so that the error of `value / scale` of an 8-byte type does not
    /// refuse a good value. The second part applies only when `scale` is `Some`; without
    /// a scale the tolerance is a millionth of a raw unit. With a scale, a scaled value of
    /// size 2^49 or more is rounded to the nearest integer. The rounding is exact (a tie
    /// goes away from zero). Every integer up to 2^53 is exact in an `f64`; above it only
    /// multiples of 2, 4, ... can be given.
    pub fn raw_from_number(&self, value: f64) -> Result<RawValue, Error> {
        let scaled = value / self.scale.unwrap_or(1.0);
        if !scaled.is_finite() {
            return Err(error(ID_VALSET, "the number is not finite"));
        }
        let size = self.kind.size();
        match self.kind {
            ValueKind::L => Err(error(ID_VALSET, "use raw_from_bool for type L")),
            ValueKind::R4 => {
                let single = scaled as f32;
                if !single.is_finite() {
                    return Err(error(ID_VALSET, "the number does not fit R4"));
                }
                RawValue::new(size, u64::from(single.to_bits()))
            }
            ValueKind::R8 => RawValue::new(size, scaled.to_bits()),
            _ => {
                let signed = self.kind.integer_sign().unwrap_or(false);
                if scaled.abs() >= TWO_POW_64 {
                    return Err(error(ID_VALSET, "the number does not fit the type"));
                }
                // Round half away from zero without an addition that could round: `as`
                // cuts toward zero, and the fraction is exact (|scaled| < 2^64).
                let cut = scaled as i128;
                let frac = scaled - cut as f64;
                let nearest = cut + i128::from(frac >= 0.5) - i128::from(frac <= -0.5);
                // The relative part is only for a scaled value, where `value / scale`
                // rounds. Without a scale the number is the raw value and is exact.
                let tolerance = if self.scale.is_some() {
                    RAW_ROUND_TOLERANCE.max(scaled.abs() * RAW_ROUND_RELATIVE * f64::EPSILON)
                } else {
                    RAW_ROUND_TOLERANCE
                };
                if (nearest as f64 - scaled).abs() > tolerance {
                    return Err(error(
                        ID_VALSET,
                        "the number is not a multiple of the scale",
                    ));
                }
                let width = BITS_PER_BYTE * size.bytes() as u32;
                let (low, high) = if signed {
                    (-(1i128 << (width - 1)), (1i128 << (width - 1)) - 1)
                } else {
                    (0, (1i128 << width) - 1)
                };
                if nearest < low || nearest > high {
                    return Err(error(ID_VALSET, "the number does not fit the type"));
                }
                // Two's complement of a negative number, cut to the width of the type.
                RawValue::new(size, (nearest as u64) & size.max_bits())
            }
        }
    }

    /// The number of a raw value, in the unit of the key: the raw value (signed for I
    /// types) times the scale. Returns [`Error::Ubx`] for type L and for a raw value
    /// whose size is not the size of the type. A U8 or I8 value above 2^53 is rounded
    /// in an `f64` (every integer up to 2^53 is exact).
    pub fn to_number(&self, raw: RawValue) -> Result<f64, Error> {
        let size = self.kind.size();
        if raw.size != size {
            return Err(error(ID_VALGET, "the value has another size than the type"));
        }
        let number = match self.kind {
            ValueKind::L => return Err(error(ID_VALGET, "use to_bool for type L")),
            ValueKind::R4 => f64::from(f32::from_bits(raw.bits as u32)),
            ValueKind::R8 => f64::from_bits(raw.bits),
            _ if self.kind.integer_sign() == Some(true) => {
                // Move the sign bit of the type to bit 63, then shift back with sign.
                let shift = u64::BITS - BITS_PER_BYTE * size.bytes() as u32;
                (((raw.bits << shift) as i64) >> shift) as f64
            }
            _ => raw.bits as f64,
        };
        Ok(number * self.scale.unwrap_or(1.0))
    }
}

/// The layers that UBX-CFG-VALSET writes and UBX-CFG-VALDEL deletes from (3.10.26.1,
/// 3.10.24.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layers {
    /// RAM: acts at once. VALDEL does not accept it.
    pub ram: bool,
    /// BBR: acts after a restart; kept over a power cycle only while a battery backup
    /// supply is present during the off period (6.3).
    pub bbr: bool,
    /// Flash: acts after a restart, when the module has a usable flash.
    pub flash: bool,
}

impl Layers {
    /// The `layers` byte of VALSET and VALDEL.
    fn mask(&self) -> u8 {
        [
            (self.ram, LAYER_RAM_BIT),
            (self.bbr, LAYER_BBR_BIT),
            (self.flash, LAYER_FLASH_BIT),
        ]
        .iter()
        .filter(|(set, _)| *set)
        .fold(0, |mask, (_, bit)| mask | bit)
    }
}

/// The layer that UBX-CFG-VALGET reads from (3.10.25.1, 6.3). It is the field `layer`, U1,
/// of CFG-VALGET (3.10.25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// RAM: the configuration that the receiver uses now. Value 0 (3.10.25).
    Ram,
    /// BBR. Value 1 (3.10.25).
    Bbr,
    /// Flash. Value 2 (3.10.25).
    Flash,
    /// Default: the values of the firmware, read only. Value 7 (3.10.25).
    Default,
    /// A value of `layer` that 3.10.25 does not list. The raw value is kept. Only a VALGET
    /// answer gives it. `valget` sends the raw value unchanged; the receiver answers a
    /// poll with an invalid layer with UBX-ACK-NAK (3.10.25).
    Other(u8),
}

impl Layer {
    /// The value of `layer` in the message: 0, 1, 2, 7, or the raw value of `Other`.
    pub fn value(self) -> u8 {
        match self {
            Layer::Ram => GET_LAYER_RAM,
            Layer::Bbr => GET_LAYER_BBR,
            Layer::Flash => GET_LAYER_FLASH,
            Layer::Default => GET_LAYER_DEFAULT,
            Layer::Other(value) => value,
        }
    }

    /// The layer of a value of `layer`. It is total: 0, 1, 2 and 7 give the listed
    /// variants, every other value gives `Other(value)`.
    pub fn from_value(value: u8) -> Layer {
        match value {
            GET_LAYER_RAM => Layer::Ram,
            GET_LAYER_BBR => Layer::Bbr,
            GET_LAYER_FLASH => Layer::Flash,
            GET_LAYER_DEFAULT => Layer::Default,
            other => Layer::Other(other),
        }
    }
}

/// Requires 1 to [`MAX_ITEMS`] items or keys.
fn check_count(id: u8, count: usize) -> Result<(), Error> {
    match count {
        0 => Err(error(id, "no item")),
        n if n > MAX_ITEMS => Err(error(id, "more than 64 items")),
        _ => Ok(()),
    }
}

/// The payload start of VALSET, VALGET and VALDEL: version 0, the `layers` or `layer`
/// byte and two more bytes.
fn request_header(layers_byte: u8, last_two: [u8; 2]) -> PayloadWriter {
    let mut payload = PayloadWriter::new();
    payload
        .put_u1(VERSION_REQUEST)
        .put_u1(layers_byte)
        .put_bytes(&last_two);
    payload
}

/// Makes UBX-CFG-VALSET (3.10.26.1), version 0: writes the items to the layers.
///
/// Returns [`Error::Ubx`] when there are no items or more than [`MAX_ITEMS`], when no
/// layer is set, when a key has no valid size bits, or when the size of a value is not
/// the size of its key (6.2). The receiver answers with an UBX-ACK-NAK, and applies
/// nothing, when a key is unknown to it or the new configuration is not valid (checked
/// only for the RAM layer). If a key is in the list twice, the last value is used.
pub fn valset(layers: Layers, items: &[(KeyId, RawValue)]) -> Result<Frame, Error> {
    check_count(ID_VALSET, items.len())?;
    let mask = layers.mask();
    if mask == 0 {
        return Err(error(ID_VALSET, "no layer is set"));
    }
    let mut payload = request_header(mask, RESERVED);
    for (key, value) in items {
        let size = key
            .size()
            .ok_or_else(|| error(ID_VALSET, "key has no valid size bits"))?;
        if size != value.size() {
            return Err(error(ID_VALSET, "value size differs from key size"));
        }
        payload.put_u4(key.value());
        value.put(&mut payload);
    }
    Frame::new(CLASS_CFG, ID_VALSET, payload.finish())
}

/// Makes the poll UBX-CFG-VALGET (3.10.25.1), version 0: asks for the values of `keys`
/// in one layer.
///
/// `position` skips that many key and value pairs of the answer; the answer holds at
/// most 64 pairs. A key can be a group wild-card (item part 0xffff, see 3.10.25.1), so
/// the keys are not checked. Returns [`Error::Ubx`] when there is no key or more than
/// [`MAX_ITEMS`]. The answer is a [`ValGet`] frame; the receiver answers with an
/// UBX-ACK-NAK when a key is unknown or the layer is not valid.
pub fn valget(layer: Layer, position: u16, keys: &[KeyId]) -> Result<Frame, Error> {
    check_count(ID_VALGET, keys.len())?;
    let mut payload = request_header(layer.value(), position.to_le_bytes());
    for key in keys {
        payload.put_u4(key.value());
    }
    Frame::new(CLASS_CFG, ID_VALGET, payload.finish())
}

/// Makes UBX-CFG-VALDEL (3.10.24.1), version 0: deletes the saved values of `keys`
/// from the BBR and Flash layers, so that they go back to the default after a restart.
///
/// Returns [`Error::Ubx`] when there is no key or more than [`MAX_ITEMS`], when
/// `layers.ram` is set (3.10.24.1 has no RAM bit) or when no layer is set.
pub fn valdel(layers: Layers, keys: &[KeyId]) -> Result<Frame, Error> {
    check_count(ID_VALDEL, keys.len())?;
    if layers.ram {
        return Err(error(ID_VALDEL, "the RAM layer cannot be deleted"));
    }
    let mask = layers.mask();
    if mask == 0 {
        return Err(error(ID_VALDEL, "no layer is set"));
    }
    let mut payload = request_header(mask, RESERVED);
    for key in keys {
        payload.put_u4(key.value());
    }
    Frame::new(CLASS_CFG, ID_VALDEL, payload.finish())
}

/// The configuration data of a message: key and value pairs one after the other with
/// no padding (6.5). The iterator gives an error once and then ends.
struct CfgData<'a> {
    fields: Fields<'a>,
    offset: usize,
    failed: bool,
}

impl<'a> CfgData<'a> {
    /// The pairs in `data`, the bytes after the 4 header bytes of the message `id`.
    fn new(id: u8, data: &'a [u8]) -> CfgData<'a> {
        CfgData {
            fields: Fields::new(CLASS_CFG, id, data),
            offset: 0,
            failed: false,
        }
    }

    /// Reads the next pair.
    fn read_pair(&self) -> Result<(KeyId, RawValue, usize), Error> {
        let key = KeyId::new(
            self.fields
                .u4(self.offset)
                .map_err(|_| self.fields.error("cfgData ends inside a key"))?,
        );
        let size = key
            .size()
            .ok_or_else(|| self.fields.error("key has no valid size bits"))?;
        let value_at = self.offset + KEY_LEN;
        let value = RawValue::read(&self.fields, value_at, size)
            .map_err(|_| self.fields.error("cfgData ends inside a value"))?;
        Ok((key, value, value_at + size.bytes()))
    }
}

impl Iterator for CfgData<'_> {
    type Item = Result<(KeyId, RawValue), Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.offset >= self.fields.len() {
            return None;
        }
        match self.read_pair() {
            Ok((key, value, next)) => {
                self.offset = next;
                Some(Ok((key, value)))
            }
            Err(error) => {
                self.failed = true;
                Some(Err(error))
            }
        }
    }
}

/// The answer of the receiver to a VALGET poll (3.10.25.2, version 1): the layer, the
/// number of skipped pairs and the pairs.
///
/// Read it with `frame.decode::<ValGet>()`. A frame of this class and id with version 0
/// is the poll itself and is an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValGet {
    /// The layer that the values come from.
    pub layer: Layer,
    /// The number of pairs skipped before this message (mirrors `position` of the poll).
    pub position: u16,
    /// The key and value pairs. The answer holds at most 64 (3.10.25.1).
    pub items: Vec<(KeyId, RawValue)>,
}

impl Message for ValGet {
    const CLASS: u8 = CLASS_CFG;
    const ID: u8 = ID_VALGET;
    const NAME: &'static str = "CFG-VALGET";

    fn from_payload(payload: &[u8]) -> Result<ValGet, Error> {
        let fields = Fields::new(CLASS_CFG, ID_VALGET, payload);
        fields.expect_min_len(DATA_AT)?;
        if fields.u1(VERSION_AT)? != VERSION_ANSWER {
            return Err(fields.error("not an answer of version 1"));
        }
        let layer = Layer::from_value(fields.u1(LAYER_AT)?);
        let position = fields.u2(POSITION_AT)?;
        let data = fields.bytes(DATA_AT, fields.len() - DATA_AT)?;
        let items = CfgData::new(ID_VALGET, data).collect::<Result<Vec<_>, _>>()?;
        Ok(ValGet {
            layer,
            position,
            items,
        })
    }
}

/// How the receiver sets itself back (`resetMode` of UBX-CFG-RST, 3.10.19).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    /// 0x00: hardware reset (watchdog) at once.
    HardwareImmediate,
    /// 0x01: controlled software reset.
    Software,
    /// 0x02: controlled software reset of the GNSS part only.
    SoftwareGnssOnly,
    /// 0x04: hardware reset (watchdog) after shutdown.
    HardwareAfterShutdown,
    /// 0x08: controlled GNSS stop.
    GnssStop,
    /// 0x09: controlled GNSS start.
    GnssStart,
}

impl ResetMode {
    /// The value of `resetMode` (3.10.19).
    pub fn value(self) -> u8 {
        match self {
            ResetMode::HardwareImmediate => 0x00,
            ResetMode::Software => 0x01,
            ResetMode::SoftwareGnssOnly => 0x02,
            ResetMode::HardwareAfterShutdown => 0x04,
            ResetMode::GnssStop => 0x08,
            ResetMode::GnssStart => 0x09,
        }
    }
}

/// Length of the payload of UBX-CFG-RST (3.10.19).
const RESET_PAYLOAD_LEN: usize = 4;

const _: () = assert!(RESET_PAYLOAD_LEN <= MAX_PAYLOAD);

/// Makes UBX-CFG-RST (3.10.19): `nav_bbr_mask` is `navBbrMask`, with the special sets
/// [`HOT_START`], [`WARM_START`] and [`COLD_START`].
///
/// Do not expect an answer: "Do not expect this message to be acknowledged by the
/// receiver" (3.10.19). [`AckWaiter`] does not wait for it.
pub fn reset(nav_bbr_mask: u16, mode: ResetMode) -> Frame {
    let mut payload = PayloadWriter::new();
    payload
        .put_u2(nav_bbr_mask)
        .put_u1(mode.value())
        .put_u1(0x00); // reserved0
    // The payload has 4 bytes, below `MAX_PAYLOAD` (checked at compile time above), so
    // `Frame::new` does not fail; the poll frame is never returned.
    Frame::new(CLASS_CFG, ID_RST, payload.finish())
        .unwrap_or_else(|_| Frame::poll(CLASS_CFG, ID_RST))
}

/// The result of waiting for the answer to a CFG message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckOutcome {
    /// UBX-ACK-ACK: the receiver processed the message.
    Acked,
    /// UBX-ACK-NAK: the receiver rejected the message.
    Rejected,
    /// No UBX-ACK-ACK or UBX-ACK-NAK came within the timeout.
    NoAnswer,
}

/// The message that is waiting for its answer.
#[derive(Clone, Copy, Debug)]
struct Pending {
    class: u8,
    id: u8,
    deadline: Duration,
    /// The message writes a CFG-SIGNAL item (6.9.23).
    signal: bool,
}

/// Matches a sent CFG message with its UBX-ACK-ACK or UBX-ACK-NAK (3.5.1, 3.9).
///
/// The waiter does no input or output and reads no clock: every call gets the time
/// `now` as a [`Duration`] since any fixed start, and the calls of one waiter use the
/// same start. The caller:
///
/// 1. sends a frame and calls [`sent`](AckWaiter::sent);
/// 2. gives every received frame to [`on_frame`](AckWaiter::on_frame) and calls
///    [`poll`](AckWaiter::poll) from time to time;
/// 3. sends the next message when [`ready`](AckWaiter::ready) is true.
///
/// One message is open at a time, because an ACK names only class and id. Frames of
/// class CFG wait for an answer, except UBX-CFG-RST (3.10.19); a frame of another class
/// does not wait. The receiver answers every message of class CFG with an UBX-ACK-ACK
/// or UBX-ACK-NAK (3.5.1), so the waiter waits for the ACK of a VALGET like for any
/// other CFG message; that the real receiver sends it after a successful VALGET is
/// `untested`. The caller keeps the waiter until [`on_frame`](AckWaiter::on_frame) or
/// [`poll`](AckWaiter::poll) gives an outcome: a late ACK of a first VALGET would
/// otherwise be taken as the answer of a second one (same class and id).
///
/// Facts for the caller:
///
/// - `on_frame` does not look at the deadline: a matching ACK that comes after it is
///   still accepted when [`poll`](AckWaiter::poll) was not called first.
/// - After [`AckOutcome::NoAnswer`] of a CFG-SIGNAL write there is no hold: the
///   [`SIGNAL_SETTLE`] time starts only after an ACK-ACK.
/// - [`sent`](AckWaiter::sent) does not look at the hold; the caller checks
///   [`ready`](AckWaiter::ready) before it sends.
/// - `sent` refuses every frame, of any class, while a message waits.
///
/// After the UBX-ACK-ACK of a VALSET that has a CFG-SIGNAL key (6.9.23), the receiver
/// resets its GNSS part, and [`ready`](AckWaiter::ready) stays false for
/// [`SIGNAL_SETTLE`]. This holds for every layer: the waiter does not look at the
/// `layers` byte.
#[derive(Clone, Debug)]
pub struct AckWaiter {
    timeout: Duration,
    pending: Option<Pending>,
    /// `ready` is false until this time.
    hold_until: Duration,
}

impl AckWaiter {
    /// Makes a waiter with this timeout. [`DEFAULT_ACK_TIMEOUT`] is a start value.
    pub fn new(timeout: Duration) -> AckWaiter {
        AckWaiter {
            timeout,
            pending: None,
            hold_until: Duration::ZERO,
        }
    }

    /// Tells the waiter that `frame` was sent at time `now`.
    ///
    /// Returns [`Error::Ubx`] when an earlier message still waits for its answer; the
    /// frame is then not waited for. When no message waits, a CFG-RST frame and a frame of
    /// another class than CFG return `Ok` and start no wait.
    pub fn sent(&mut self, frame: &Frame, now: Duration) -> Result<(), Error> {
        if self.pending.is_some() {
            return Err(Error::Ubx {
                class: frame.class(),
                id: frame.id(),
                reason: "the previous message has no answer yet",
            });
        }
        if frame.class() != CLASS_CFG || frame.id() == ID_RST {
            return Ok(());
        }
        self.pending = Some(Pending {
            class: frame.class(),
            id: frame.id(),
            deadline: now.saturating_add(self.timeout),
            signal: writes_signal_item(frame),
        });
        Ok(())
    }

    /// Gives a received frame to the waiter at time `now`. Returns
    /// [`AckOutcome::Acked`] or [`AckOutcome::Rejected`] when the frame is an
    /// UBX-ACK-ACK or UBX-ACK-NAK of the waiting message (same class and id), and
    /// `None` for every other frame. The wait ends with the outcome.
    pub fn on_frame(&mut self, frame: &Frame, now: Duration) -> Option<AckOutcome> {
        let pending = self.pending?;
        let (class, id, outcome) = if let Some(Ok(ack)) = frame.decode::<AckAck>() {
            (ack.class, ack.id, AckOutcome::Acked)
        } else if let Some(Ok(nak)) = frame.decode::<AckNak>() {
            (nak.class, nak.id, AckOutcome::Rejected)
        } else {
            return None;
        };
        if (class, id) != (pending.class, pending.id) {
            return None;
        }
        self.pending = None;
        if outcome == AckOutcome::Acked && pending.signal {
            self.hold_until = now.saturating_add(SIGNAL_SETTLE);
        }
        Some(outcome)
    }

    /// Returns [`AckOutcome::NoAnswer`] once, when the message waits and `now` is at or
    /// after the time of sending plus the timeout; the wait ends. `None` otherwise.
    pub fn poll(&mut self, now: Duration) -> Option<AckOutcome> {
        let pending = self.pending?;
        if now >= pending.deadline {
            self.pending = None;
            Some(AckOutcome::NoAnswer)
        } else {
            None
        }
    }

    /// True when the caller can send the next message: no message waits and the
    /// [`SIGNAL_SETTLE`] time after a CFG-SIGNAL write is over.
    pub fn ready(&self, now: Duration) -> bool {
        self.pending.is_none() && now >= self.hold_until
    }
}

/// The end of one UBX-CFG-VALGET poll, given by [`ValGetPoll::result`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValGetResult {
    /// The answer of the receiver (3.10.25.2), or `None` when none was taken.
    pub answer: Option<ValGet>,
    /// How the wait for the UBX-ACK-ACK or UBX-ACK-NAK of the poll ended (3.9).
    pub outcome: AckOutcome,
}

/// One open UBX-CFG-VALGET poll (3.10.25): it holds the answer and the outcome of the
/// [`AckWaiter`] until the poll is complete.
///
/// The type does no input or output and reads no clock: the caller gives the time as a
/// [`Duration`] since any fixed start, like for [`AckWaiter`]. The caller:
///
/// 1. sends the poll made by [`valget`], calls [`AckWaiter::sent`] and makes the poll
///    with [`ValGetPoll::new`] at the same time, with the timeout of the waiter;
/// 2. gives every received frame to [`ValGetPoll::on_frame`] and to the waiter, calls
///    [`AckWaiter::poll`] from time to time, and gives each outcome of the waiter to
///    [`ValGetPoll::on_outcome`];
/// 3. sends no next frame until [`ValGetPoll::result`] gives `Some`, also after the
///    UBX-ACK-ACK: the receiver may send the answer after its ACK, and 3.10.25 does
///    not fix the order of the two.
///
/// The poll is complete when the answer and the UBX-ACK-ACK came, in either order; when
/// the UBX-ACK-NAK came; when the waiter gave [`AckOutcome::NoAnswer`], with or without
/// an answer; or when the UBX-ACK-ACK came without an answer and the deadline of the
/// poll is over (the waiter gives no `NoAnswer` after an ACK, so this case ends the
/// poll; the answer may be lost or may not exist).
///
/// An answer is taken when its layer and position are those of the poll. A late answer
/// of an earlier poll with the same layer and position is taken too, so a caller marks
/// the result as not certain when an earlier poll of the session ended without its
/// answer, and its `outcome` is not certain when an earlier UBX-CFG-VALGET ended with
/// [`AckOutcome::NoAnswer`]: its late ACK has the same class and id (3.9). Without an
/// outcome the result stays `None`; a caller that never calls [`AckWaiter::poll`] never
/// sees the end of a poll with no ACK.
#[derive(Clone, Debug)]
pub struct ValGetPoll {
    layer: Layer,
    position: u16,
    deadline: Duration,
    answer: Option<ValGet>,
    outcome: Option<AckOutcome>,
}

impl ValGetPoll {
    /// A poll of `layer` with `position`, sent at `now`. Give it the timeout of the
    /// waiter; the poll then ends at the latest at `now + timeout`, when the caller
    /// calls [`AckWaiter::poll`] and gives the poll its outcome.
    pub fn new(layer: Layer, position: u16, now: Duration, timeout: Duration) -> ValGetPoll {
        ValGetPoll {
            layer,
            position,
            deadline: now.saturating_add(timeout),
            answer: None,
            outcome: None,
        }
    }

    /// Takes a received frame. Returns true when it is the answer of this poll: a
    /// CFG-VALGET of version 1 with the layer and the position of the poll, and no
    /// answer was taken before. Every other frame is not taken.
    pub fn on_frame(&mut self, frame: &Frame) -> bool {
        if self.answer.is_some() {
            return false;
        }
        match frame.decode::<ValGet>() {
            Some(Ok(answer)) if answer.layer == self.layer && answer.position == self.position => {
                self.answer = Some(answer);
                true
            }
            _ => false,
        }
    }

    /// Takes the outcome that [`AckWaiter`] gave for this poll.
    pub fn on_outcome(&mut self, outcome: AckOutcome) {
        self.outcome = Some(outcome);
    }

    /// The result when the poll is complete at `now`, else `None`.
    pub fn result(&self, now: Duration) -> Option<ValGetResult> {
        let outcome = self.outcome?;
        let complete = match outcome {
            AckOutcome::Rejected | AckOutcome::NoAnswer => true,
            AckOutcome::Acked => self.answer.is_some() || now >= self.deadline,
        };
        complete.then(|| ValGetResult {
            answer: self.answer.clone(),
            outcome,
        })
    }
}

/// True when `frame` is a VALSET with an item of the group CFG-SIGNAL (6.9.23). A
/// payload that cannot be read counts only the items before the error.
fn writes_signal_item(frame: &Frame) -> bool {
    if frame.id() != ID_VALSET {
        return false;
    }
    let Some(data) = frame.payload().get(DATA_AT..) else {
        return false;
    };
    CfgData::new(ID_VALSET, data)
        .map_while(Result::ok)
        .any(|(key, _)| key.group() == GROUP_SIGNAL)
}

#[cfg(test)]
mod tests;
