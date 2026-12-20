//! The RTCM 3 legacy observation messages 1004 and 1012 against the C program `convbin` at
//! the reference commit, on the public file `testdata/rtcm/testglo.rtcm3`.
//!
//! Checks: `observations_equal_c_output` (the epochs of the decoder, after the rules of
//! `convbin`, equal the observation records of the stored 3.04 file of run t1: values
//! within half a print step, LLI equal, same epoch count) and
//! `glonass_time_of_day_equals_c_epoch_time` (the 1012 messages alone, so that the time of
//! day is completed from the time of the decoder, give the epoch times of the C file). The
//! run is in section 20 of `testdata/reference/commands.txt`. Each assert message starts
//! with the id of its check; search the id in this file to find the check.

mod common;
mod convbin;

use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Output, Rtcm3Reader};

/// The file and the stored C output of run t1.
const RTCM_FILE: &str = "rtcm/testglo.rtcm3";
const C_OBSERVATIONS: &str = "reference/testglo_304.obs";
const C_FRAMES: &str = "reference/testglo_rtcm3_frames.txt";

/// The time of the option `-tr` of run t1: year, month, day, hour, minute, second.
const START_TIME: [f64; 6] = [2009.0, 12.0, 18.0, 23.0, 7.0, 0.0];

/// The messages that carry observations in this file.
const GPS_DUAL: u16 = 1004;
const GLONASS_DUAL: u16 = 1012;

/// The epochs of the decoder for the whole file, and the number of frames of each message.
fn decode_file() -> (Vec<ObsEpoch>, [usize; 2]) {
    let bytes = std::fs::read(common::testdata(RTCM_FILE)).expect("test file");
    let mut reader = Rtcm3Reader::new();
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(CalendarFields::from_raw(START_TIME)).expect("time"));
    reader.push(&bytes);
    let mut epochs = Vec::new();
    let mut counts = [0; 2];
    while let Some(frame) = reader.next_frame() {
        let number = frame.number();
        let result = decoder.decode_frame(&frame);
        if number == GPS_DUAL || number == GLONASS_DUAL {
            counts[usize::from(number == GLONASS_DUAL)] += 1;
            let Ok(output) = result else {
                panic!("O0 message {number} gave an error");
            };
            if let Rtcm3Output::Epoch(epoch) = output {
                epochs.push(epoch);
            }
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

/// O1: the decoder saw as many 1004 and 1012 frames as the C trace lists, and there are
/// epochs. O2: the epochs equal the stored 3.04 observation file of run t1: the number of
/// written epochs, then `convbin::compare_observations_304` (types, satellites and their
/// order, time, values within half a print step, LLI digits).
#[test]
fn observations_equal_c_output() {
    let (epochs, counts) = decode_file();
    assert!(
        counts == [c_frame_count(GPS_DUAL), c_frame_count(GLONASS_DUAL)],
        "O1A the frames of 1004 and 1012 equal the C trace"
    );
    assert!(counts[0] > 0 && counts[1] > 0, "O1B the file has both");
    let obs = convbin::read_obs_304(&common::testdata(C_OBSERVATIONS));
    let scanned = convbin::scanned_types_304(&epochs);
    let (written, shared) = convbin::written_epochs_304(&epochs, &obs.types);
    assert!(shared == 0, "O2A a slot has two signals");
    assert!(!obs.epochs.is_empty(), "O2B the C file has epochs");
    assert!(
        written.len() == obs.epochs.len() && epochs.len() == obs.epochs.len(),
        "O2C the number of epochs equals the C file"
    );
    assert!(
        obs.epochs.len() == counts[1],
        "O2D one epoch for each 1012 message (the last message of an epoch)"
    );
    convbin::compare_observations_304(&written, &obs, &scanned);
}

/// T1: only the 1012 frames go to the decoder, so each epoch time comes from the time of
/// day of the message, completed with the time of the decoder (`adjday_glot`,
/// `src/rtcm3.c:219-233`), never from a 1004 message. One epoch for each 1012 frame, and its
/// time equals the time of the epoch of the stored C file (the GLONASS time of day is the
/// time of the same epoch) within half a print step of the file.
#[test]
fn glonass_time_of_day_equals_c_epoch_time() {
    let bytes = std::fs::read(common::testdata(RTCM_FILE)).expect("test file");
    let mut reader = Rtcm3Reader::new();
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(CalendarFields::from_raw(START_TIME)).expect("time"));
    reader.push(&bytes);
    let mut times = Vec::new();
    while let Some(frame) = reader.next_frame() {
        if frame.number() != GLONASS_DUAL {
            continue;
        }
        let Ok(Rtcm3Output::Epoch(epoch)) = decoder.decode_frame(&frame) else {
            panic!("T1A a 1012 frame gave no epoch");
        };
        times.push(epoch.time);
    }
    let obs = convbin::read_obs_304(&common::testdata(C_OBSERVATIONS));
    assert!(
        times.len() == obs.epochs.len(),
        "T1B one epoch for each C epoch"
    );
    for (time, epoch) in times.iter().zip(&obs.epochs) {
        let c_time =
            Time::from_calendar(CalendarFields::from_raw(epoch.calendar)).expect("C epoch time");
        assert!(
            (*time - c_time).abs() <= convbin::print_bound(convbin::SECOND_DECIMALS),
            "T1C the epoch time equals the C file"
        );
    }
}
