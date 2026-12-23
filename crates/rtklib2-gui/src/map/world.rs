//! The format of the built-in world map, the file `assets/world.bin`.

/// The units of a longitude or latitude in the file for one degree.
pub(crate) const UNITS_PER_DEGREE: f64 = 10_000.0;

/// The first bytes of the file.
pub(crate) const MAGIC: &[u8; 4] = b"RWM1";

/// The check sum of the body of the file: FNV-1a of 64 bits (Fowler, Noll, Vo).
pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}
