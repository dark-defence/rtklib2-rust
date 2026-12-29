// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The signal and tracking mode numbers of the bias messages: the code of each number,
//! `None` for a number that is not used. The values are RTKLIB-EX values.

use rtklib2_core::signal::Code;
use rtklib2_core::signal::Code::*;

/// GPS in an RTCM message.
#[rustfmt::skip]
pub(super) const RTCM_GPS: &[Option<Code>] = &[
    Some(L1C), Some(L1P), Some(L1W), Some(L1S), Some(L1L), Some(L2C), Some(L2D),
    Some(L2S), Some(L2L), Some(L2X), Some(L2P), Some(L2W), Some(L2Y), Some(L2M),
    Some(L5I), Some(L5Q), Some(L5X), Some(L1S), Some(L1L), Some(L1X),
];

/// GLONASS in an RTCM message.
#[rustfmt::skip]
pub(super) const RTCM_GLONASS: &[Option<Code>] = &[
    Some(L1C), Some(L1P), Some(L2C), Some(L2P), Some(L4A), Some(L4B), Some(L4X),
    Some(L6A), Some(L6B), Some(L6X), Some(L3I), Some(L3Q), Some(L3X),
];

/// Galileo in an RTCM message.
#[rustfmt::skip]
pub(super) const RTCM_GALILEO: &[Option<Code>] = &[
    Some(L1A), Some(L1B), Some(L1C), Some(L1X), Some(L1Z), Some(L5I), Some(L5Q),
    Some(L5X), Some(L7I), Some(L7Q), Some(L7X), Some(L8I), Some(L8Q), Some(L8X),
    Some(L6A), Some(L6B), Some(L6C), Some(L6X), Some(L6Z),
];

/// QZSS in an RTCM message.
#[rustfmt::skip]
pub(super) const RTCM_QZSS: &[Option<Code>] = &[
    Some(L1C), Some(L1S), Some(L1L), Some(L2S), Some(L2L), Some(L2X), Some(L5I),
    Some(L5Q), Some(L5X), Some(L6S), Some(L6L), Some(L6X), Some(L1X), Some(L1Z),
    Some(L5D), Some(L5P), Some(L5Z), Some(L6E), Some(L6Z),
];

/// BeiDou in an RTCM message.
#[rustfmt::skip]
pub(super) const RTCM_BEIDOU: &[Option<Code>] = &[
    Some(L2I), Some(L2Q), Some(L2X), Some(L6I), Some(L6Q), Some(L6X), Some(L7I),
    Some(L7Q), Some(L7X), Some(L1D), Some(L1P), Some(L1X), Some(L5D), Some(L5P),
    Some(L5X), Some(L1A), None, None, Some(L6A),
];

/// SBAS in an RTCM message.
#[rustfmt::skip]
pub(super) const RTCM_SBAS: &[Option<Code>] = &[
    Some(L1C), Some(L5I), Some(L5Q),
];

/// GPS in message 4076.
#[rustfmt::skip]
pub(super) const IGS_GPS: &[Option<Code>] = &[
    Some(L1C), Some(L1P), Some(L1W), Some(L1S), Some(L1L), Some(L2C), Some(L2D),
    Some(L2S), Some(L2L), None, Some(L2P), Some(L2W), None, None, Some(L5I), Some(L5Q),
];

/// GLONASS in message 4076.
#[rustfmt::skip]
pub(super) const IGS_GLONASS: &[Option<Code>] = &[
    Some(L1C), Some(L1P), Some(L2C), Some(L2P), Some(L4A), Some(L4B), Some(L6A),
    Some(L6B), Some(L3I), Some(L3Q),
];

/// Galileo in message 4076.
#[rustfmt::skip]
pub(super) const IGS_GALILEO: &[Option<Code>] = &[
    Some(L1A), Some(L1B), Some(L1C), None, None, Some(L5I), Some(L5Q), None, Some(L7I),
    Some(L7Q), None, None, None, None, Some(L6A), Some(L6B), Some(L6C),
];

/// QZSS in message 4076.
#[rustfmt::skip]
pub(super) const IGS_QZSS: &[Option<Code>] = &[
    Some(L1C), Some(L1S), Some(L1L), Some(L2S), Some(L2L), None, Some(L5I), Some(L5Q),
    None, Some(L6S), Some(L6L), None, None, None, None, None, None, Some(L6E),
];

/// BeiDou in message 4076.
#[rustfmt::skip]
pub(super) const IGS_BEIDOU: &[Option<Code>] = &[
    Some(L2I), Some(L2Q), None, Some(L6I), Some(L6Q), None, Some(L7I), Some(L7Q), None,
    Some(L1D), Some(L1P), None, Some(L5D), Some(L5P), None, Some(L1A), None, None,
    Some(L6A),
];

/// SBAS in message 4076.
#[rustfmt::skip]
pub(super) const IGS_SBAS: &[Option<Code>] = &[
    Some(L1C), Some(L5I), Some(L5Q),
];
