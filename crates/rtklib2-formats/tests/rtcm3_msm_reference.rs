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
//! Receiver options: `invprr_head_equals_c_convbin` (option `-INVPRR`, the first 9 epochs of
//! run o4) and `station_option_equals_c_convbin` (option `-STA=`, runs s1 and s2); the runs
//! are in section 23. Each assert message starts with the id of its check; search the id in
//! this file to find the check.
//!
//! No C check for: Galileo, SBAS and NavIC signals, the messages MSM1 to MSM6, a change of
//! the station id inside a file (the public data have one id), the error for more than 64
//! cells, the choice of a slot by code priority (the C file finds each value by its code;
//! `rtcm3_codes_reference.rs` checks it on the RINEX 2.11 file), the NEXOBS limit, the
//! GLONASS channel from the ephemeris, invalid values and the half-cycle flag (the public
//! data have none of them).

mod common;
mod convbin;

use convbin::{FieldText, Obs304Text};
use rtklib2_core::obs::{ObsEpoch, SatObs};
use rtklib2_core::sat::System;
use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Options, Rtcm3Output, Rtcm3Reader};
use std::collections::{BTreeMap, BTreeSet};

/// The time of the option `-tr` of the runs g1 and d1: year, month, day, hour, minute,
/// second.
const START_TIME: [f64; 6] = [2012.0, 10.0, 13.0, 23.0, 59.0, 44.0];

/// The MSM7 messages of the file and the number of frames of each (the C frame list).
const MSM_NUMBERS: [u16; 4] = [1077, 1087, 1117, 1127];

/// The frame list of the C trace of the original file.
const C_FRAMES: &str = "reference/GMSD7_20121014_rtcm3_frames.txt";

/// A decoder with the time of the C runs and the receiver options `options`.
fn decoder_with(options: &str) -> Rtcm3Decoder {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(START_TIME).expect("time"));
    decoder.set_options(Rtcm3Options::from_options(options).expect("options"));
    decoder
}

/// The epochs of the decoder for a whole file, and the number of frames of each MSM
/// message.
fn decode_file(file: &str, options: &str) -> (Vec<ObsEpoch>, [usize; 4]) {
    let bytes = std::fs::read(common::testdata(file)).expect("test file");
    let mut reader = Rtcm3Reader::new();
    let mut decoder = decoder_with(options);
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
    options: &str,
    c_observations: &str,
    compare: impl Fn(&[ObsEpoch], &Obs304Text),
) -> Vec<ObsEpoch> {
    let (epochs, counts) = decode_file(file, options);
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

/// The values of one satellite by RINEX type (kind letter and code): the value (`None` =
/// blank) and the LLI digit (`None` = blank). A type is in the map when its field has a
/// value or an LLI digit.
type TypeValues = BTreeMap<String, (Option<f64>, Option<u8>)>;

/// The values of a satellite of the decoder: for each signal and each kind of
/// `TYPE_KINDS`, the value of `signal_kind_value` and the LLI digit of `printed_lli`.
fn decoder_values(sat: &SatObs) -> TypeValues {
    let mut values = TypeValues::new();
    for signal in &sat.signals {
        for kind in convbin::TYPE_KINDS {
            let value = convbin::signal_kind_value(signal, kind);
            let lli = convbin::printed_lli(Some(signal), kind);
            if value.is_some() || lli.is_some() {
                let key = format!("{kind}{}", signal.code.rinex());
                let old = values.insert(key, (value, lli));
                assert!(old.is_none(), "D2A one signal of each code in a satellite");
            }
        }
    }
    values
}

/// The values of a satellite line of the C file: the fields with a value or an LLI digit,
/// by the header type of their column.
fn c_values(types: &[String], fields: &[FieldText]) -> TypeValues {
    types
        .iter()
        .zip(fields)
        .filter(|(_, field)| field.value.is_some() || field.lli.is_some())
        .map(|(rinex_type, field)| (rinex_type.clone(), (field.value, field.lli)))
        .collect()
}

/// D2: the epochs of the decoder against the 3.04 file of C, by type, with no model of the
/// writer of C. C finds the field of a header type by its code (`rinex3_slot`), so the
/// slot of a signal does not matter. Each epoch has the time and the satellites (in order)
/// of the C epoch; each satellite has the same types with a value or an LLI digit, each
/// value within half a print step and the same LLI digit. A rule of the writer of C that
/// drops an epoch, a satellite or a value would make this compare fail. D2G: the header
/// types of each system are the types with a value in the decoder epochs (C lists a type
/// when a value of it is not 0, `src/convrnx.c:798-803`).
fn compare_by_type(epochs: &[ObsEpoch], obs: &Obs304Text) {
    let mut decoder_types: BTreeMap<System, BTreeSet<String>> = BTreeMap::new();
    for (epoch, text) in epochs.iter().zip(&obs.epochs) {
        let c_time = Time::from_calendar(text.calendar);
        assert!(c_time.is_ok(), "D2B the time of the file is a time");
        let difference = epoch.time - c_time.unwrap_or(epoch.time);
        let bound = convbin::print_bound(convbin::SECOND_DECIMALS);
        assert!(difference.abs() <= bound, "D2B the epoch time");
        let same_satellites = epoch
            .satellites
            .iter()
            .map(|sat| sat.satellite)
            .eq(text.satellites.iter().copied());
        assert!(same_satellites, "D2C the satellites and their order");
        for (sat, fields) in epoch.satellites.iter().zip(&text.fields) {
            let system = sat.satellite.system();
            let decoder = decoder_values(sat);
            let c = c_values(obs.types_of(system), fields);
            assert!(
                decoder.keys().eq(c.keys()),
                "D2D the types with a value or an LLI digit"
            );
            for ((value, lli), (c_value, c_lli)) in decoder.values().zip(c.values()) {
                let same_value = match (value, c_value) {
                    (Some(value), Some(printed)) => {
                        convbin::printed_value_matches(*value, *printed)
                    }
                    (None, None) => true,
                    _ => false,
                };
                assert!(same_value, "D2E the value of the field");
                assert!(lli == c_lli, "D2F the LLI digit");
            }
            let types = decoder_types.entry(system).or_default();
            for (rinex_type, (value, _)) in decoder {
                if value.is_some() {
                    types.insert(rinex_type);
                }
            }
        }
    }
    decoder_types.retain(|_, types| !types.is_empty());
    let header: BTreeMap<System, BTreeSet<String>> = obs
        .types
        .iter()
        .map(|(system, list)| (*system, list.iter().cloned().collect()))
        .collect();
    assert!(
        header == decoder_types,
        "D2G the header types of each system"
    );
}

/// G1: the original file. C adds 14 s to the BeiDou time (`src/rtcm3.c:2300`) and a satellite
/// of another time starts a new epoch (`src/rtcm3.c:2223-2226`), so each epoch holds
/// BeiDou satellites only, as the C file does.
#[test]
fn original_file_equals_c_convbin() {
    let epochs = compare_with_c(
        "rtcm/GMSD7_20121014.rtcm3",
        "",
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
        "",
        "reference/GMSD7_20121014_bdt_304.obs",
        compare_by_type,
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

/// The file with BeiDou time, for the receiver option runs.
const BDT_FILE: &str = "rtcm/GMSD7_20121014_bdt.rtcm3";

/// O1: option `-INVPRR` (run o4 of section 23, the first 9 epochs of the file). The decoder
/// gives the whole file, so it has more epochs than the C file (O1A); the first epochs equal
/// the C file by type, so every Doppler value has the sign of C (`compare_by_type`, D2E).
#[test]
fn invprr_head_equals_c_convbin() {
    let (epochs, _) = decode_file(BDT_FILE, "-INVPRR");
    let obs = convbin::read_obs_304(&common::testdata(
        "reference/GMSD7_20121014_bdt_head_invprr_304.obs",
    ));
    let head = obs.epochs.len();
    assert!(head > 0, "O1A the C file has epochs");
    assert!(epochs.len() > head, "O1B the decoder has more epochs");
    compare_by_type(&epochs[..head], &obs);
}

/// The error of each MSM7 frame of the file with BeiDou time for a station option, and the
/// epochs that came: `(frames, errors, epochs)`.
fn station_run(options: &str) -> (usize, usize, usize) {
    let bytes = std::fs::read(common::testdata(BDT_FILE)).expect("test file");
    let mut reader = Rtcm3Reader::new();
    let mut decoder = decoder_with(options);
    reader.push(&bytes);
    let (mut frames, mut errors, mut epochs) = (0, 0, 0);
    while let Some(frame) = reader.next_frame() {
        let result = decoder.decode_frame(&frame);
        if MSM_NUMBERS.contains(&frame.number()) {
            frames += 1;
            errors += usize::from(result.is_err());
        }
        epochs += usize::from(matches!(result, Ok(Rtcm3Output::Epoch(_))));
    }
    (frames, errors, epochs)
}

/// S1: option `-STA=611` (run s2 of section 23) gives the epochs of run d1: the station id
/// of the file is 611, so the option changes nothing. S2: option `-STA=612` (run s1) makes
/// every MSM7 frame an error (C `test_staid` returns 0, then -1, `src/rtcm3.c:283-285`,
/// `2328`) and no epoch comes, as C writes no observation file.
#[test]
fn station_option_equals_c_convbin() {
    compare_with_c(
        BDT_FILE,
        "-STA=611",
        "reference/GMSD7_20121014_bdt_304.obs",
        compare_by_type,
    );
    let (frames, errors, epochs) = station_run("-STA=612");
    assert!(frames > 0, "S2A the file has MSM7 frames");
    assert!(errors == frames, "S2B every MSM7 frame is an error");
    assert!(epochs == 0, "S2C no epoch comes");
}
