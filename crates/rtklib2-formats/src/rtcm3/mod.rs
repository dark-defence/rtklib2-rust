// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! RTCM 3: the frame reader and writer, the decoder and the encoder.
//!
//! [`Rtcm3Reader`] cuts RTCM 3 frames out of a byte stream and checks the CRC-24Q. A
//! [`Rtcm3Frame`] keeps the 3 header bytes and the payload, so a decoder reads at the bit
//! positions of the frame. [`Rtcm3Decoder`] holds the decoder state and decodes a frame
//! into an [`Rtcm3Output`]:
//!
//! - the station messages 1005, 1006, 1007, 1008, 1033 and 1230 into a [`StationInfo`];
//! - observation messages 1002, 1004, 1010 and 1012 into an
//!   [`ObsEpoch`](rtklib2_core::obs::ObsEpoch); 1001, 1003, 1009 and 1011 read headers
//!   only and can complete an epoch without adding measurements;
//! - the MSM observation messages 1074 to 1077, 1084 to 1087, 1094 to 1097, 1104 to 1107,
//!   1114 to 1117, 1124 to 1127 and 1134 to 1137 into an
//!   [`ObsEpoch`](rtklib2_core::obs::ObsEpoch); 1071 to 1073 and the same in the other
//!   systems read the header only;
//! - the ephemeris messages 1019, 1020, 1042, 1044, 1045 and 1046 into a
//!   [`NavEvent`](crate::navmsg::NavEvent);
//! - the messages of state space corrections 1057 to 1068, 1240 to 1270 and 4076 into a
//!   [`SsrMessage`].
//!
//! Observation epochs use
//! [`CodeSelection::decoder_slots`](rtklib2_core::obs::CodeSelection::decoder_slots).
//! All retained source slots stay available, including extra slots and holes; positioning
//! reads final primary slots. Explicit epoch `code_selection = None` uses best raw values.
//!
//! The code takes byte slices and uses no file and no clock. It uses `core` and `alloc`
//! only, except `f64::sqrt` of `std` in the ephemeris encoders.
//!
//! [`Rtcm3Encoder`] holds the encoder state and writes the station messages 1005, 1006,
//! 1007, 1008, 1033 and 1230 and the ephemeris messages 1019, 1020, 1042, 1044, 1045 and
//! 1046, legacy observations 1001 to 1004 and 1009 to 1012, plus MSM1 to MSM7 for GPS,
//! GLONASS, Galileo, QZSS and BeiDou as frames; [`Rtcm3Frame::to_bytes`] gives its bytes
//! with the CRC-24Q.
//!
//! [`Rtcm3ConvertConfig`] compiles an ordered output list. [`Rtcm3Converter`] converts
//! UBX or RTCM 3 byte blocks with caller-supplied GPST and ticks, preserving independent
//! output history. It forces all ephemerides and supports every encoded number above.
//! No input block means no cycle call in a stream server; explicit converter calls,
//! including empty calls, check cycles after event output.
//!
//! - KD-CV1: conversion lists require 1 to 32 complete supported entries, finite periods,
//!   and cyclic milliseconds that fit signed 32-bit integers after truncation. Invalid
//!   entries give typed errors with original one-based comma position. RTKLIB-EX skips
//!   bad text, accepts partial scans and stops after 32. Receiver-option errors contain
//!   fixed reasons, never caller values.
//! - KD-CV2: an encoding failure returns a typed error with a complete generated prefix
//!   and scalar counters. Bad received frames/messages count and decoding continues;
//!   unavailable navigation records produce no frame. RTKLIB-EX silently skips failed
//!   writes.
//!
//! Known differences from RTKLIB-EX (each has its text in the rustdoc of the item):
//!
//! - KD-RC1, KD-RC2: [`Rtcm3Reader`].
//! - KD-RC3, KD-RC4: [`StationInfo`].
//! - KD-RC5, KD-RC6: [`Rtcm3Decoder`].
//! - KD-RC7: [`Rtcm3Options::from_options`].
//! - The labels `KD-RS` of the state space corrections: [`SsrMessage`].
//! - KD-RM1: the MSM messages, in the module doc of the source file `rtcm3/msm.rs`.
//! - KD-RE1 to KD-RE3, KD-RE5, KD-RE6: the ephemeris messages, in the module doc of
//!   `rtcm3/eph.rs`; the week rule of KD-RE1 to KD-RE3 also in [`Rtcm3Decoder::set_time`].
//! - KD-RW1 to KD-RW14: [`Rtcm3Encoder`].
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
//! let frame = reader.next_frame().ok_or("missing frame")?;
//! let Rtcm3Output::Station(station) = decoder.decode_frame(&frame)? else {
//!     return Err("expected station".into());
//! };
//! assert_eq!(station.station_id, Some(611));
//! assert_eq!(station.itrf, 5);
//! assert!(reader.next_frame().is_none());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod convert;
mod decoder;
mod encoder;
mod eph;
mod eph_encode;
mod frame;
mod station;
mod station_encode;

mod legacy;
mod legacy_encode;
mod obs;
mod obs_encode;

mod msm;
mod msm_encode;
mod options;
mod ssr;

pub use convert::{ConverterStats, Rtcm3ConvertConfig, Rtcm3Converter};
pub use decoder::{Rtcm3Decoder, Rtcm3Output, Rtcm3Stats};
pub use encoder::Rtcm3Encoder;
pub use frame::{ReaderStats, Rtcm3Frame, Rtcm3Reader};
pub use options::Rtcm3Options;
pub use ssr::SsrMessage;
pub use station::{DeltaType, StationInfo};
