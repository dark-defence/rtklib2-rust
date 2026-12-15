//! Navigation messages of the satellites, shared by all receiver formats.
//!
//! The modules hold the decoders of the messages that a satellite broadcasts. They
//! work on the bits of the message and know nothing of the receiver format that
//! delivered them (in this crate: UBX, through `ubx::sfrbx` and `ubx::rxm_sfrb`).
//! They take values and byte slices and use only `core` and `alloc` items.
//!
//! - `bits` reads and writes bit fields (the one owner of this access; private to
//!   the crate);
//! - [`gps_lnav`] decodes the GPS and QZSS legacy navigation message (LNAV) into an
//!   [`Ephemeris`] and the [`Klobuchar`] ionosphere parameters (GPS and QZSS);
//! - [`glonass`] decodes the GLONASS navigation strings into a
//!   [`GlonassEphemeris`];
//! - [`galileo_inav`] decodes the Galileo I/NAV pages into an [`Ephemeris`] and keeps
//!   the [`GalileoIonosphere`] values;
//! - [`beidou`] decodes the BeiDou D1 and D2 subframes into an [`Ephemeris`] and the
//!   D1 ionosphere parameters ([`Klobuchar`] form);
//! - [`sbas`] reads SBAS messages ([`sbas::SbasMessage`]) and makes the SBAS ephemeris of
//!   message type 9 with [`sbas::SbasNav`].

use rtklib2_core::atmos::Klobuchar;
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris};

pub mod beidou;
pub(crate) mod bits;
pub mod galileo_inav;
pub mod glonass;
pub mod gps_lnav;
pub mod sbas;

/// A result of a navigation message decoder.
///
/// New kinds of results can be added in a later version, so a `match` needs a wildcard
/// arm.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "an event is moved once to the caller and not stored; a Box would add one allocation per ephemeris"
)]
#[non_exhaustive]
pub enum NavEvent {
    /// A new broadcast ephemeris of one satellite, in Kepler elements (GPS, QZSS, Galileo
    /// and BeiDou; SBAS for an RTCM 3 message 1019 with a PRN of 40 or more, as in C,
    /// `src/rtcm3.c:851-852`).
    Ephemeris(Ephemeris),
    /// The ionosphere parameters of the Klobuchar model, GPS (C `ion_gps`).
    Klobuchar(Klobuchar),
    /// The ionosphere parameters of the Klobuchar model, QZSS (C `ion_qzs`).
    QzssKlobuchar(Klobuchar),
    /// The ionosphere parameters of the Klobuchar model, BeiDou D1 (C `ion_cmp`).
    BeiDouKlobuchar(Klobuchar),
    /// A new broadcast ephemeris of one GLONASS satellite.
    GlonassEphemeris(GlonassEphemeris),
    /// An SBAS message: UBX RXM-SFRB of an SBAS PRN, RXM-SFRBX of SBAS and of QZSS L1S (C
    /// return value 3, `src/rcv/ublox.c:1309` and `1186`). [`sbas::SbasNav`] makes the
    /// ephemeris of message type 9 from it.
    SbasMessage(sbas::SbasMessage),
}

/// The ionosphere values of the Galileo I/NAV word type 5 (C `ion_gal`, `ion[0-3]`).
///
/// The values are the coefficients `ai0`, `ai1`, `ai2` of the NeQuick model and the
/// region flags. The RINEX header gets `ai` only (C `out_iono_sys`, `src/rinex.c:2636`).
/// It is no [`NavEvent`]: C stores it before the ephemeris test of the same word, so
/// the decoder keeps the last value (`GalileoInav::ionosphere`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GalileoIonosphere {
    /// `ai0` in sfu, `ai1` in sfu/degree and `ai2` in sfu/degree^2 (C `ion[0-2]`).
    pub ai: [f64; 3],
    /// The 5 region flags as an integer (C `ion[3]`).
    pub flags: u8,
}
