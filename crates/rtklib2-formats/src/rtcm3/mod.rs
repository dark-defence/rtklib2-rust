// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! RTCM 3: the frame reader and the station messages.
//!
//! The frame type `Rtcm3Frame` keeps the 3 header bytes and the payload, as the C buffer
//! `rtcm->buff` does, so a decoder reads with the C bit positions. The code uses `core` and
//! `alloc` only.

mod decoder;
mod frame;
pub mod station;

pub use decoder::{Rtcm3Decoder, Rtcm3Output};
pub use frame::{ReaderStats, Rtcm3Frame, Rtcm3Reader};
pub use station::{DeltaType, StationInfo};
