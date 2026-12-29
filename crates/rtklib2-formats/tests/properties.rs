//! Bounded laws of public formats and positioning inputs. No accuracy claim.

mod common;

pub mod rtcm3_encoding;

mod rtk_harness;

#[path = "properties/runner.rs"]
mod runner;

#[path = "properties/antex.rs"]
mod antex;

#[path = "properties/time.rs"]
mod time;

#[path = "properties/frames.rs"]
mod frames;

#[path = "properties/station.rs"]
mod station;

#[path = "properties/station_file.rs"]
mod station_file;

#[path = "properties/earth_files.rs"]
mod earth_files;

#[path = "properties/ephemeris.rs"]
mod ephemeris;

#[path = "properties/legacy.rs"]
mod legacy;

#[path = "properties/msm.rs"]
mod msm;

#[path = "properties/pos.rs"]
mod pos;

#[path = "properties/position.rs"]
mod position;

#[path = "properties/precise_files.rs"]
mod precise_files;

#[path = "properties/options.rs"]
mod options;

#[path = "properties/rinex_obs.rs"]
mod rinex_obs;

#[path = "properties/rinex_nav.rs"]
mod rinex_nav;

use rtklib2_formats::rtcm3::Rtcm3Frame;

fn field_units(value: f64, step: f64) -> i64 {
    assert!(value.is_finite());
    (value / step).round() as i64
}

fn transmitted(frame: Rtcm3Frame) -> Rtcm3Frame {
    let bytes = frame.to_bytes();
    let (mut frames, reader) = common::read_rtcm3_frames(&bytes, 11);
    assert_eq!(frames.len(), 1);
    assert_eq!(reader.stats().frames, 1);
    assert_eq!(reader.stats().bad_crc, 0);
    assert_eq!(reader.stats().skipped_bytes, 0);
    assert_eq!(frames[0].to_bytes().len(), bytes.len());
    frames.remove(0)
}

#[path = "properties/ssr.rs"]
mod ssr;
