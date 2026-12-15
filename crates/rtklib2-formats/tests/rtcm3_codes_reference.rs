//! The code options of the RTCM 3 decoder against the C program `convbin` at the reference
//! commit, on the first 9 epochs of the public file
//! `testdata/rtcm/GMSD7_20121014_bdt.rtcm3`.
//!
//! The RINEX 3 writer of C finds a field by its code, so a code option shows only in a
//! RINEX 2.11 file: the writer takes the first slot that fits a type (`obsindex`,
//! `src/rinex.c:2374-2436`). The runs o5 (no option) and o6 (`-GL2X -RL1P`) are in
//! section 23 of `testdata/reference/commands.txt`. The decoder gets the whole file; its
//! first epochs equal the epochs of the C file: the time, the satellites of the systems
//! that a 2.11 file holds (GPS, GLONASS, SBAS, Galileo) in order, and for each header type
//! the value and the LLI digit of the first signal that fits. The signals of a satellite
//! come in slot order, and the writer takes the first fit in slot order, so the order is
//! all that the compare needs. Each assert message starts with the id of its check; search
//! the id in this file to find the check.
//!
//! No C check for: Galileo, SBAS and NavIC signals (the file has none), the options
//! `-JLss`, `-CLss`, `-SLss`, `-ELss` and `-ILss` (a 2.11 file holds no QZSS, BeiDou or
//! NavIC, and the file has no SBAS or Galileo signal), the limit of the extended slots, a
//! later signal of higher priority that moves the earlier one of its frequency to an
//! extended slot (`src/rtcm3.c:2144`; no run of the file has such a case).

mod common;
mod convbin;

use convbin::SLOTS;
use rtklib2_core::obs::{ObsEpoch, SignalObs};
use rtklib2_core::sat::System;
use rtklib2_core::signal::{Code, CodeOptions};
use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Options, Rtcm3Output};

/// The file with BeiDou time.
const FILE: &str = "rtcm/GMSD7_20121014_bdt.rtcm3";

/// The time of the option `-tr` of the runs o5 and o6: year, month, day, hour, minute, second.
const START_TIME: [f64; 6] = [2012.0, 10.0, 13.0, 23.0, 59.0, 44.0];

/// The stored 2.11 file of run o5 (no option).
const DEFAULT_HEAD: &str = "reference/GMSD7_20121014_bdt_head_211.obs";

/// The stored 2.11 file of run o6 (`-GL2X -RL1P`).
const CODES_HEAD: &str = "reference/GMSD7_20121014_bdt_head_codes_211.obs";

/// The epochs of the decoder for the whole file with the receiver options `options`.
fn decode_epochs(options: &str) -> Vec<ObsEpoch> {
    let bytes = common::read_bytes(FILE);
    let (frames, _) = common::read_rtcm3_frames(&bytes, bytes.len());
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(START_TIME).expect("time"));
    decoder.set_options(Rtcm3Options::from_options(options).expect("options"));
    let mut epochs = Vec::new();
    for frame in &frames {
        if let Ok(Rtcm3Output::Epoch(epoch)) = decoder.decode_frame(frame) {
            epochs.push(epoch);
        }
    }
    epochs
}

/// The signals of a satellite in the first slots, in order (empty slots are left out; the
/// writer of C skips them and takes the first fit).
fn first_slots(signals: &[SignalObs]) -> [Option<SignalObs>; SLOTS] {
    let mut slots: [Option<SignalObs>; SLOTS] = Default::default();
    for (slot, signal) in slots.iter_mut().zip(signals) {
        *slot = Some(signal.clone());
    }
    slots
}

/// C1: the C file has epochs and the decoder has more of them (the C run stops at the end of
/// the head of the file). C2: each of the first epochs has the time and the satellites of the C epoch.
/// C3: each header type is blank exactly when the first fitting signal has no value, and
/// has its value and its LLI digit otherwise.
fn compare_head(options: &str, c_file: &str) {
    let obs = convbin::read_obs_211(&common::testdata(c_file));
    let head = obs.epochs.len();
    assert!(head > 0, "C1 the C file has epochs");
    let epochs = decode_epochs(options);
    assert!(epochs.len() > head, "C1 the decoder has more epochs");
    for (epoch, text) in epochs.iter().zip(&obs.epochs) {
        let c_time = Time::from_calendar(text.calendar);
        assert!(c_time.is_ok(), "C2 the time of the file is a time");
        let difference = epoch.time - c_time.unwrap_or(epoch.time);
        assert!(
            difference.abs() <= convbin::print_bound(convbin::SECOND_DECIMALS),
            "C2 the epoch time"
        );
        let kept: Vec<_> = epoch
            .satellites
            .iter()
            .filter(|sat| convbin::in_version_211(sat.satellite.system()))
            .collect();
        let same_satellites = kept
            .iter()
            .map(|sat| sat.satellite)
            .eq(text.satellites.iter().copied());
        assert!(same_satellites, "C2 the satellites and their order");
        for (sat, fields) in kept.iter().zip(&text.fields) {
            let slots = first_slots(&sat.signals);
            let codes = convbin::slot_codes(&slots);
            for (rinex_type, field) in obs.types.iter().zip(fields) {
                let kind = char::from(rinex_type.bytes().next().expect("type"));
                let slot = convbin::rinex2_slot(
                    convbin::RINEX_VERSION,
                    sat.satellite.system(),
                    &codes,
                    rinex_type,
                );
                let signal = slot.and_then(|index| slots[index].as_ref());
                let value = signal.and_then(|signal| convbin::signal_kind_value(signal, kind));
                assert!(
                    value.is_some() == field.value.is_some(),
                    "C3 the field is blank exactly when there is no value"
                );
                if let (Some(value), Some(printed)) = (value, field.value) {
                    assert!(
                        convbin::printed_value_matches(value, printed),
                        "C3 the value of the field"
                    );
                }
                assert!(
                    field.lli == convbin::printed_lli(signal, kind),
                    "C3 the LLI digit"
                );
            }
        }
    }
}

/// The lines of a stored file after the header.
fn data_lines(file: &str) -> Vec<String> {
    let text = String::from_utf8(common::read_bytes(file)).expect("ASCII file");
    text.lines()
        .skip_while(|line| !line.contains("END OF HEADER"))
        .skip(1)
        .map(str::to_owned)
        .collect()
}

/// The run without an option (o5): the compare holds with the table priority.
#[test]
fn default_head_equals_c_convbin() {
    compare_head("", DEFAULT_HEAD);
}

/// The run with `-GL2X -RL1P` (o6). Premise (C4): the two C files differ in at least one
/// data line, so the compare of this test can fail for a decoder that ignores the options.
#[test]
fn code_options_equal_c_convbin() {
    assert!(
        data_lines(DEFAULT_HEAD) != data_lines(CODES_HEAD),
        "C4 the option changes the C file"
    );
    compare_head("-GL2X -RL1P", CODES_HEAD);
}

/// C5: another crate can build the options with the public items only (the struct is
/// `non_exhaustive`) and set them in a decoder.
#[test]
#[allow(
    clippy::field_reassign_with_default,
    reason = "a non_exhaustive struct of another crate has no struct update syntax"
)]
fn options_can_be_built_by_another_crate() {
    let mut codes = CodeOptions::default();
    assert!(codes.choose(System::Gps, Code::L2X));
    let mut options = Rtcm3Options::default();
    options.all_ephemerides = true;
    options.station = Some(611);
    options.codes = codes;
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_options(options);
    assert!(
        decoder.options() == &options,
        "C5 the decoder keeps the options"
    );
    assert!(decoder.options().codes == codes, "C5 the code options");
}
