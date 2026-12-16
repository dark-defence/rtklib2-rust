// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The SBAS broadcast ephemeris record (the GEO navigation message).

use crate::sat::Satellite;
use crate::time::Time;

/// An SBAS broadcast ephemeris record (the GEO navigation message, message type 9).
///
/// This is the C type `seph_t` (`src/rtklib.h:713-723`), with the values that C
/// `decode_sbstype9` (`src/sbas.c:226-268`) sets, or for a RINEX file C `decode_seph`
/// (`src/rinex.c:1367-1398`). Times are GPS time. Position is in m, velocity in m/s and
/// acceleration in m/s^2, in the ECEF frame of the message.
#[derive(Clone, Debug, PartialEq)]
pub struct SbasEphemeris {
    /// Satellite.
    pub satellite: Satellite,
    /// Reference time of the ephemeris (C `t0`).
    pub t0: Time,
    /// Time of the message frame (C `tof`).
    pub tof: Time,
    /// URA index of the message, 0 to 15 (C `sva`).
    pub sva: u8,
    /// Health. Message type 9: 1 for the URA index 15, else 0 (`src/sbas.c:244`). RINEX
    /// file: value 6 of the record (`src/rinex.c:1394`).
    pub svh: u32,
    /// Position at `t0` (m).
    pub position: [f64; 3],
    /// Velocity at `t0` (m/s).
    pub velocity: [f64; 3],
    /// Acceleration at `t0` (m/s^2).
    pub acceleration: [f64; 3],
    /// Clock offset at `t0` (s).
    pub af0: f64,
    /// Clock drift (s/s).
    pub af1: f64,
}
