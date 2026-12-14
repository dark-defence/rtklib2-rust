//! The RTCM 3 MSM decoders against the C program `convbin` at the reference commit, on the
//! public file `testdata/rtcm/GMSD7_20121014.rtcm3` and its copy with BeiDou time
//! `testdata/rtcm/GMSD7_20121014_bdt.rtcm3`.
//!
//! The file holds MSM7 messages of GPS (1077), GLONASS (1087), QZSS (1117) and BeiDou
//! (1127), 257 of each. The decoder gets the time of the option `-tr` of the C run and all
//! frames in file order. Checks: `original_file_equals_c_convbin` (the epochs of the
//! original file equal the stored 3.04 file of run g1: C adds 14 s to the BeiDou time and
//! keeps only the BeiDou records, so the epochs hold BeiDou only) and
//! `bdt_file_equals_c_convbin` (the epochs of the changed file equal the stored 3.04 file
//! of run d1: GPS, GLONASS, QZSS and BeiDou; values, Doppler and LLI within half a print
//! step). The files and the runs are in section 20 of `testdata/reference/commands.txt`.
//! Each assert message starts with the id of its check; search the id in this file to find
//! the check.
//!
//! No C check for: Galileo, SBAS and NavIC signals, the messages MSM1 to MSM6, the station
//! id test and the error for more than 64 cells (the public data have none of them).

mod common;
mod convbin;

use convbin::{Obs304Text, SLOTS, WrittenEpoch, WrittenSat};
use rtklib2_core::obs::{ObsEpoch, SatObs};
use rtklib2_core::sat::System;
use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Output, Rtcm3Reader};
use std::collections::BTreeSet;

/// The time of the option `-tr` of the runs g1 and d1: year, month, day, hour, minute,
/// second.
const START_TIME: [f64; 6] = [2012.0, 10.0, 13.0, 23.0, 59.0, 44.0];

/// The MSM7 messages of the file and the number of frames of each (the C frame list).
const MSM_NUMBERS: [u16; 4] = [1077, 1087, 1117, 1127];

/// The frame list of the C trace of the original file.
const C_FRAMES: &str = "reference/GMSD7_20121014_rtcm3_frames.txt";

/// The epochs of the decoder for a whole file, and the number of frames of each MSM
/// message.
fn decode_file(file: &str) -> (Vec<ObsEpoch>, [usize; 4]) {
    let bytes = std::fs::read(common::testdata(file)).expect("test file");
    let mut reader = Rtcm3Reader::new();
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(START_TIME).expect("time"));
    reader.push(&bytes);
    let mut epochs = Vec::new();
    let mut counts = [0; 4];
    while let Some(frame) = reader.next_frame() {
        let number = frame.number();
        let result = decoder.decode_frame(&frame);
        let Some(index) = MSM_NUMBERS.iter().position(|&n| n == number) else {
            continue;
        };
        counts[index] += 1;
        let Ok(output) = result else {
            panic!("M0A message {number} gave an error");
        };
        if let Rtcm3Output::Epoch(epoch) = output {
            epochs.push(epoch);
        }
    }
    (epochs, counts)
}

/// The number of frames of a message in the stored frame list of the C trace.
fn c_frame_count(number: u16) -> usize {
    let list = std::fs::read_to_string(common::testdata(C_FRAMES)).expect("frame list");
    list.lines()
        .filter(|line| line.split(' ').next() == Some(&number.to_string()))
        .count()
}

/// M1: the decoder saw as many frames of each MSM7 message as the C trace lists, and there
/// are epochs. M2: the epochs equal the stored 3.04 observation file: the number of epochs
/// and of 1127 messages (the last message of an epoch), then `compare` runs the compare of
/// the values. Returns the epochs.
fn compare_with_c(
    file: &str,
    c_observations: &str,
    compare: impl Fn(&[ObsEpoch], &Obs304Text),
) -> Vec<ObsEpoch> {
    let (epochs, counts) = decode_file(file);
    let listed = MSM_NUMBERS.map(c_frame_count);
    assert!(
        counts == listed,
        "M1A the frames of each MSM7 message equal the C trace"
    );
    assert!(
        counts.iter().all(|&n| n > 0),
        "M1B the file has all four messages"
    );
    let obs = convbin::read_obs_304(&common::testdata(c_observations));
    assert!(!obs.epochs.is_empty(), "M2B the C file has epochs");
    assert!(
        epochs.len() == obs.epochs.len(),
        "M2C the number of epochs equals the C file"
    );
    assert!(
        obs.epochs.len() == counts[3],
        "M2D one epoch for each 1127 message (the last message of an epoch)"
    );
    compare(&epochs, &obs);
    epochs
}

/// The compare of `convbin`: `written_epochs_304` (which gives each signal the slot of the
/// u-blox decoder), then `compare_observations_304`.
fn compare_u_blox_slots(epochs: &[ObsEpoch], obs: &Obs304Text) {
    let scanned = convbin::scanned_types_304(epochs);
    let (written, shared) = convbin::written_epochs_304(epochs, &obs.types);
    assert!(shared == 0, "M3A a slot has two signals");
    assert!(
        written.len() == obs.epochs.len(),
        "M3B the written epochs equal the C file"
    );
    convbin::compare_observations_304(&written, obs, &scanned);
}

/// A satellite as it is written: the signals of the decoder in the order of their slots, so
/// the signal of a header type is the one with the code of the type (`rinex3_slot` takes the
/// first slot that has the code).
fn written_satellite(sat: &SatObs) -> WrittenSat {
    let mut slots: [Option<_>; SLOTS] = Default::default();
    for (slot, signal) in slots.iter_mut().zip(&sat.signals) {
        *slot = Some(signal.clone());
    }
    WrittenSat {
        satellite: sat.satellite,
        slots,
    }
}

/// The compare of the MSM data. The MSM decoder puts two signals of one frequency in two
/// slots (the better one in the slot of the frequency, the other in an extended slot, C
/// `sigindex`), so the slots of the u-blox decoder (`c_slots`) do not fit. The epochs are
/// written as they are (the satellite order of the decoder, empty epochs left out) and the
/// types of the C header are the scan: the compare of `compare_observations_304` then checks
/// satellites, times, values and LLI against the C file (H3 to H5). T1: every value of the
/// decoder has a type in the header of its system, so the scan of C finds no signal that the
/// decoder lacks.
fn compare_by_code(epochs: &[ObsEpoch], obs: &Obs304Text) {
    let mut written = Vec::new();
    for epoch in epochs {
        let satellites: Vec<WrittenSat> = epoch
            .satellites
            .iter()
            .filter(|sat| {
                let list = obs.types_of(sat.satellite.system());
                sat.signals
                    .iter()
                    .any(|signal| list.iter().any(|t| t[1..] == *signal.code.rinex()))
            })
            .map(written_satellite)
            .collect();
        if !satellites.is_empty() {
            written.push(WrittenEpoch {
                time: epoch.time,
                satellites,
            });
        }
    }
    let scanned: Vec<_> = obs
        .types
        .iter()
        .map(|(system, list)| (*system, list.iter().cloned().collect::<BTreeSet<String>>()))
        .collect();
    assert!(
        written.len() == obs.epochs.len(),
        "M4A the written epochs equal the C file"
    );
    convbin::compare_observations_304(&written, obs, &scanned);
    for sat in epochs.iter().flat_map(|epoch| &epoch.satellites) {
        let list = obs.types_of(sat.satellite.system());
        for signal in &sat.signals {
            let values = [
                ('C', signal.pseudorange),
                ('L', signal.phase),
                ('D', signal.doppler),
                ('S', signal.snr),
            ];
            for (kind, value) in values {
                let wanted = format!("{kind}{}", signal.code.rinex());
                assert!(
                    value.is_none_or(|value| value == 0.0) || list.contains(&wanted),
                    "T1A a value of the decoder has no type in the C header"
                );
            }
        }
    }
}

/// G1: the original file. C adds 14 s to the BeiDou time (`src/rtcm3.c:2300`) and a satellite
/// of another time starts a new epoch (`src/rtcm3.c:2223-2226`), so each epoch holds
/// BeiDou satellites only, as the C file does.
#[test]
fn original_file_equals_c_convbin() {
    let epochs = compare_with_c(
        "rtcm/GMSD7_20121014.rtcm3",
        "reference/GMSD7_20121014_304.obs",
        compare_u_blox_slots,
    );
    assert!(
        epochs.iter().all(|epoch| epoch
            .satellites
            .iter()
            .all(|sat| sat.satellite.system() == System::BeiDou)),
        "G1A only BeiDou satellites"
    );
}

/// D1: the file with BeiDou time. The four systems have one epoch time, so every epoch
/// holds GPS, GLONASS, QZSS and BeiDou satellites.
#[test]
fn bdt_file_equals_c_convbin() {
    let epochs = compare_with_c(
        "rtcm/GMSD7_20121014_bdt.rtcm3",
        "reference/GMSD7_20121014_bdt_304.obs",
        compare_by_code,
    );
    let systems = |epoch: &ObsEpoch| {
        [System::Gps, System::Glonass, System::Qzss, System::BeiDou].map(|system| {
            epoch
                .satellites
                .iter()
                .any(|sat| sat.satellite.system() == system)
        })
    };
    assert!(
        epochs.iter().all(|epoch| systems(epoch) == [true; 4]),
        "D1A each epoch holds the four systems"
    );
}
