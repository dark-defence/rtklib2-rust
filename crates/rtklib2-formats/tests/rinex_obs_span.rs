//! The observation reader with options: time span and step, slip flags of the epochs that
//! are left out, the signals of the engines. The hand made cases take their expected values
//! from the rules of `rtklib2_formats::rinex::read_obs_with` and the RINEX 2.11 and 3.04
//! columns.

mod common;

use common::testdata;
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

/// A line of epoch flag 5 with no records. `None`: a blank time.
fn mark(second: Option<f64>) -> String {
    second.map_or_else(
        || format!("{:28}5  0\n", ""),
        |second| format!(" 05  4  2  0  0{second:>11.7}  5  0\n"),
    )
}

/// The second and the epoch index of each mark.
fn marks(obs: &RinexObs) -> Vec<(f64, usize)> {
    obs.marks
        .iter()
        .map(|m| (((m.time - at(0.0)) * 10.0).round() / 10.0, m.epoch))
        .collect()
}

/// Epochs at the seconds 10, 11, ... with the given lines between them.
fn marked(lines: &[String]) -> String {
    header() + &lines.concat()
}

#[test]
fn a_mark_goes_to_the_next_epoch() {
    let text = marked(&[
        mark(Some(9.0)),
        epoch(10.0, None),
        mark(Some(10.2)),
        mark(Some(10.4)),
        epoch(11.0, None),
        mark(None),
        epoch(12.0, None),
        mark(Some(12.5)),
    ]);
    let obs = read(&text, &ObsReadOptions::default());
    assert_eq!(marks(&obs), [(9.0, 0), (10.2, 1), (10.4, 1), (12.5, 3)]);
    assert_eq!(obs.epochs.len(), 3);
}

#[test]
fn a_late_mark_goes_to_the_last_epoch_when_two_are_kept() {
    let text = marked(&[
        epoch(10.0, None),
        mark(Some(9.5)),
        epoch(11.0, None),
        mark(Some(10.5)),
        mark(Some(11.0)),
        epoch(12.0, None),
    ]);
    let obs = read(&text, &ObsReadOptions::default());
    // After one epoch the late mark stays at the next one, as in RTKLIB-EX.
    assert_eq!(marks(&obs), [(9.5, 1), (10.5, 1), (11.0, 2)]);
}

#[test]
fn marks_follow_the_span_and_not_the_step() {
    let text = marked(&[
        mark(Some(9.0)),
        epoch(10.0, None),
        epoch(11.0, None),
        mark(Some(11.5)),
        epoch(12.0, None),
        mark(Some(13.0)),
        epoch(13.5, None),
        mark(Some(14.0)),
    ]);
    let mut options = options(Some(5.0));
    options.start = Some(at(10.0));
    options.end = Some(at(13.0));
    let obs = read(&text, &options);
    assert_eq!(seconds(&obs.epochs), [10.0]);
    assert_eq!(marks(&obs), [(11.5, 1), (13.0, 1)]);
}

#[test]
fn a_mark_of_a_glonass_time_file_is_turned_to_gps_time() {
    let head = [
        labelled(
            "     2.10           OBSERVATION DATA    G (GPS)",
            "RINEX VERSION / TYPE",
        ),
        labelled("     2    C1    L1", "# / TYPES OF OBSERV"),
        labelled(
            "  2005     4     2     0     0    0.0000000     GLO",
            "TIME OF FIRST OBS",
        ),
        labelled("", "END OF HEADER"),
    ]
    .concat();
    let text = head + &mark(Some(10.5)) + &epoch(11.0, None);
    // GPS time was 13 s ahead of UTC in 2005.
    let obs = read(&text, &ObsReadOptions::default());
    assert_eq!(marks(&obs), [(23.5, 0)]);
    assert_eq!(seconds(&obs.epochs), [24.0]);
}

/// The 24 epochs and the mark lines of the stored file, counted in its text: a mark stands
/// before the epoch with the number of epoch lines that come before it.
#[test]
fn the_stored_file_gives_its_marks() {
    let path = testdata("reference/ubx_20080526_tm2_304.obs");
    let file = std::fs::read(path).unwrap();
    let all = read_obs_with(file.as_slice(), &ObsReadOptions::default()).unwrap();
    // GPS week 1481, time of week (s).
    let tow = [107967.3, 107970.4, 107987.5, 107976.6, 108000.5, 107988.5];
    let places = [3, 6, 10, 12, 22, 24];
    let check = |obs: &RinexObs, places: &[usize]| {
        assert_eq!(obs.marks.len(), tow.len());
        for ((mark, want), place) in obs.marks.iter().zip(tow).zip(places) {
            let (week, got) = mark.time.to_gps_week();
            assert_eq!((week, mark.epoch), (1481, *place), "{want}");
            assert!((got - want).abs() < 1e-3, "{got} {want}");
        }
    };
    assert_eq!(all.epochs.len(), 24);
    check(&all, &places);

    // With a step of 5 s the epochs at whole 5 s stay, and each mark.
    let on_step = |e: &&ObsEpoch| (e.time.to_gps_week().1 + 0.025) % 5.0 <= 0.05;
    let thin = read_obs_with(file.as_slice(), &options(Some(5.0))).unwrap();
    assert_eq!(
        seconds(&thin.epochs),
        seconds(
            &all.epochs
                .iter()
                .filter(on_step)
                .cloned()
                .collect::<Vec<_>>()
        )
    );
    let kept = places.map(|place| all.epochs[..place].iter().filter(on_step).count());
    check(&thin, &kept);
}
