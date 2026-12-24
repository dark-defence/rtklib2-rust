//! The observation reader with options: time span and step, slip flags of the epochs that
//! are left out, the signals of the engines. The hand made cases take their expected values
//! from the rules of `rtklib2_formats::rinex::read_obs_with` and the RINEX 2.11 and 3.04
//! columns.

use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use rtklib2_formats::rinex::{ObsReadOptions, RinexObs, read_obs_with};

fn labelled(data: &str, label: &str) -> String {
    format!("{data:<60}{label}\n")
}

/// The header of a RINEX 2.10 GPS file with the types `C1` and `L1`.
fn header() -> String {
    [
        labelled(
            "     2.10           OBSERVATION DATA    G (GPS)",
            "RINEX VERSION / TYPE",
        ),
        labelled("     2    C1    L1", "# / TYPES OF OBSERV"),
        labelled("", "END OF HEADER"),
    ]
    .concat()
}

/// One epoch of the satellite G03. No phase: `None`; else the loss of lock digit.
fn epoch(second: f64, lli: Option<u8>) -> String {
    let phase = lli.map_or(String::new(), |lli| format!("{:>14}{lli}", "100000000.000"));
    format!(" 05  4  2  0  0{second:>11.7}  0  1G 3\n  24767686.375  {phase}\n")
}

fn file(epochs: &[(f64, Option<u8>)]) -> String {
    let body: String = epochs.iter().map(|&(s, lli)| epoch(s, lli)).collect();
    header() + &body
}

fn options(interval: Option<f64>) -> ObsReadOptions {
    let mut options = ObsReadOptions::default();
    options.interval = interval;
    options
}

fn read(text: &str, options: &ObsReadOptions) -> RinexObs {
    read_obs_with(text.as_bytes(), options).unwrap()
}

/// The time `second` of the first minute of the test files.
fn at(second: f64) -> Time {
    Time::from_calendar(rtklib2_core::time::CalendarFields::from_raw([
        2005.0, 4.0, 2.0, 0.0, 0.0, second,
    ]))
    .unwrap()
}

/// The second of each epoch.
fn seconds(epochs: &[ObsEpoch]) -> Vec<f64> {
    epochs.iter().map(|e| e.time - at(0.0)).collect()
}

/// The loss of lock bits of the one signal of each epoch.
fn flags(obs: &RinexObs) -> Vec<u8> {
    obs.epochs
        .iter()
        .map(|e| e.satellites[0].signals[0].lli)
        .collect()
}

#[test]
fn a_flag_of_a_left_out_epoch_waits_for_a_phase() {
    let text = file(&[
        (0.0, Some(0)),
        (1.0, Some(1)),
        (2.0, None),
        (4.0, Some(0)),
        (6.0, Some(0)),
    ]);
    let obs = read(&text, &options(Some(2.0)));
    assert_eq!(seconds(&obs.epochs), [0.0, 2.0, 4.0, 6.0]);
    assert_eq!(flags(&obs), [0, 0, 1, 0]);
}

#[test]
fn the_half_cycle_bit_is_not_carried() {
    let text = file(&[
        (0.0, Some(0)),
        (1.0, Some(3)),
        (2.0, Some(0)),
        (3.0, Some(2)),
    ]);
    let obs = read(&text, &options(Some(2.0)));
    assert_eq!(flags(&obs), [0, 1]);
}

#[test]
fn a_flag_before_the_start_goes_to_the_first_kept_epoch() {
    let text = file(&[(0.0, Some(1)), (1.0, Some(0)), (2.0, Some(0))]);
    let mut options = options(None);
    options.start = Some(at(1.0));
    let obs = read(&text, &options);
    assert_eq!(flags(&obs), [1, 0]);
}

#[test]
fn start_and_end_have_the_tolerance_of_c() {
    let text = file(&[
        (0.0, None),
        (1.97, None),
        (1.98, None),
        (3.0, None),
        (4.02, None),
        (4.03, None),
    ]);
    let mut options = options(None);
    options.start = Some(at(2.0));
    options.end = Some(at(4.0));
    let obs = read(&text, &options);
    let got = seconds(&obs.epochs);
    for (got, want) in got.iter().zip([1.98, 3.0, 4.02]) {
        assert!((got - want).abs() < 1e-6, "{got} {want}");
    }
    assert_eq!(got.len(), 3);
}

#[test]
fn engine_signals_only_keeps_the_selected_codes() {
    let text = [
        labelled(
            "     3.04           OBSERVATION DATA    G (GPS)",
            "RINEX VERSION / TYPE",
        ),
        labelled("G    3 C1W C1C L1C", "SYS / # / OBS TYPES"),
        labelled("", "END OF HEADER"),
        "> 2005 04 02 00 00  0.0000000  0  1\n".to_owned(),
        format!(
            "G03{:>14}  {:>14}  {:>14}\n",
            "24767686.375", "24767687.000", "1.000"
        ),
    ]
    .concat();
    let codes = |options: &ObsReadOptions| -> Vec<Code> {
        read(&text, options).epochs[0].satellites[0]
            .signals
            .iter()
            .map(|s| s.code)
            .collect()
    };
    let mut options = ObsReadOptions::default();
    assert_eq!(codes(&options), [Code::L1W, Code::L1C]);
    options.engine_signals_only = true;
    assert_eq!(codes(&options), [Code::L1C]);
}

#[test]
fn engine_signals_only_keeps_all_signals_without_a_selection() {
    let text = file(&[(0.0, Some(0))]);
    let mut options = ObsReadOptions::default();
    options.engine_signals_only = true;
    assert_eq!(
        read(&text, &options).epochs,
        read(&text, &Default::default()).epochs
    );
}
