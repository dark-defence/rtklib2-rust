// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! RTCM 3: the frame reader and the message decoder.
//!
//! [`Rtcm3Reader`] cuts RTCM 3 frames out of a byte stream and checks the CRC-24Q. A
//! [`Rtcm3Frame`] keeps the 3 header bytes and the payload, as the C buffer `rtcm->buff`
//! does, so a decoder reads with the C bit positions. [`Rtcm3Decoder`] holds the state of
//! the C `rtcm_t` and decodes a frame into an [`Rtcm3Output`]:
//!
//! - the station messages 1005, 1006, 1007, 1008, 1033 and 1230 into a [`StationInfo`];
//! - the observation messages 1001 to 1004 and 1009 to 1012 into an
//!   [`ObsEpoch`](rtklib2_core::obs::ObsEpoch).
//!
//! The code uses `core` and `alloc` only: byte slices, no file, no clock.
//!
//! Known differences from C (each has its text in the rustdoc of the item):
//!
//! - KD-RC1, KD-RC2: [`Rtcm3Reader`].
//! - KD-RC3, KD-RC4: [`StationInfo`].
//! - KD-RC5, KD-RC6: [`Rtcm3Decoder`].
//!
//! ```
//! use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Output, Rtcm3Reader};
//!
//! // A frame of message 1005: station 611, ITRF 5, a position and the CRC-24Q.
//! let bytes = [
//!     0xD3, 0x00, 0x13, 0x3E, 0xD2, 0x63, 0x14, 0x36, 0xFD, 0xB8, 0x0D, 0xDE, 0x08, 0x00,
//!     0x5B, 0x2B, 0xC1, 0x08, 0xA7, 0xB9, 0x8D, 0x3D, 0x78, 0xA8, 0x9E,
//! ];
//! let mut reader = Rtcm3Reader::new();
//! let mut decoder = Rtcm3Decoder::new();
//! reader.push(&bytes);
//! while let Some(frame) = reader.next_frame() {
//!     if let Ok(Rtcm3Output::Station(station)) = decoder.decode_frame(&frame) {
//!         assert_eq!(station.station_id, Some(611));
//!     }
//! }
//! ```

mod decoder;
mod eph;
mod frame;
mod station;

mod legacy;
mod obs;

pub use decoder::{Rtcm3Decoder, Rtcm3Output};
pub use frame::{ReaderStats, Rtcm3Frame, Rtcm3Reader};
pub use station::{DeltaType, StationInfo};
