// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! SBAS messages in pass 2 of the converter: the line of the SBAS message log and the
//! SBAS record of the navigation file. The replay of the approximate position in pass 1
//! (`convert::scan`) runs the same function with no output and no log, so its store
//! takes the SBAS records as the decoder store of C does.

use std::io;

use rtklib2_core::ephemeris::SbasEphemeris;
use rtklib2_core::sat::System;
use rtklib2_core::time::Time;

use super::options::ConvertOptions;
use super::screen::{is_handover_duplicate, screent};
use super::write::{NavTarget, navigation_kind};
use crate::Error;
use crate::navmsg::sbas::{SbasMessage, SbasNav};
use crate::rinex::write_sbas_ephemeris;

/// The SBAS state of pass 2: the SBAS records of the decoder, the time of the last
/// message for the guard of a hand-over and the count of log lines.
#[derive(Default)]
pub(crate) struct SbasState {
    nav: SbasNav,
    guard: Option<Time>,
    pub(crate) log_count: usize,
}

impl SbasState {
    /// The SBAS records of the decoder store, in the order of the SBAS record array of C
    /// ([`SbasNav::records`]).
    pub(crate) fn records(&self) -> Vec<SbasEphemeris> {
        self.nav.records().cloned().collect()
    }
}

/// Writes one SBAS message: its line in the log and, for a new ephemeris of message type
/// 9, the SBAS record. The steps, in this order: time of the message; screen with start
/// and end, tolerance 0.025 s and no interval; hand-over guard with the option
/// tolerance, set only by a message that passed the screen; satellite: PRN 120 to 158
/// SBAS, 183 to 191 the QZSS satellite of the PRN plus 10, else nothing; excluded
/// satellite; log line and its count when the log is open, also for a system that is not
/// in the options; with SBAS in the options, a new record of type 9 ([`SbasNav::push`])
/// to the file of the version: version 3 the mixed file, version 2 the SBAS file. An
/// output of the kind that is not open writes and counts nothing. Gives `true` when a
/// new record entered the store, also when no output takes it.
pub(crate) fn convert_sbas(
    options: &ConvertOptions,
    targets: &mut [NavTarget<'_>],
    log: Option<&mut (dyn io::Write + '_)>,
    state: &mut SbasState,
    message: &SbasMessage,
) -> Result<bool, Error> {
    // The decoder gives a time of week inside a week.
    let Ok(time) = Time::from_gps_week(message.week, f64::from(message.tow)) else {
        return Ok(false);
    };
    if !screent(time, options.start, options.end, None) {
        return Ok(false);
    }
    if is_handover_duplicate(time, state.guard, options.tolerance) {
        return Ok(false);
    }
    state.guard = Some(time);
    let Some(satellite) = message.satellite() else {
        return Ok(false);
    };
    if options.excluded.contains(&satellite) {
        return Ok(false);
    }
    if let Some(log) = log {
        let mut line = String::new();
        message.write_log_line(&mut line)?;
        log.write_all(line.as_bytes())?;
        state.log_count += 1;
    }
    if !options.systems.contains(&System::Sbas) {
        return Ok(false);
    }
    let Some(record) = state.nav.push(message) else {
        return Ok(false);
    };
    let Some(kind) = navigation_kind(options.version, System::Sbas) else {
        return Ok(true);
    };
    let Some(target) = targets.iter_mut().find(|target| target.kind == kind) else {
        return Ok(true);
    };
    let mut text = String::new();
    write_sbas_ephemeris(&mut text, &target.header, &record)?;
    target.sink.write_all(text.as_bytes())?;
    target.count += 1;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::screen::tests::at;
    use crate::convert::write::tests::{options, targets};
    use crate::navmsg::sbas::tests::{TYPE_9, message};
    use crate::rinex::NavFileKind;
    use rtklib2_core::sat::Satellite;

    /// What `convert_sbas` gave for a list of messages.
    struct Run {
        log: String,
        /// The text and the count of each navigation output, in the order of the kinds.
        navigation: Vec<(String, usize)>,
        log_count: usize,
    }

    /// Runs the messages through one `SbasState`, with one output for each kind. The
    /// headers take the systems of the options.
    fn run(
        options: &ConvertOptions,
        kinds: &[NavFileKind],
        with_log: bool,
        messages: &[SbasMessage],
    ) -> Run {
        let mut buffers: Vec<Vec<u8>> = kinds.iter().map(|_| Vec::new()).collect();
        let mut targets = targets(options, kinds, &mut buffers);
        let mut log = Vec::new();
        let mut state = SbasState::default();
        for message in messages {
            let sink = with_log.then_some(&mut log as &mut dyn io::Write);
            convert_sbas(options, &mut targets, sink, &mut state, message).unwrap();
        }
        let counts: Vec<usize> = targets.iter().map(|target| target.count).collect();
        drop(targets);
        Run {
            log: String::from_utf8(log).unwrap(),
            navigation: buffers
                .into_iter()
                .zip(counts)
                .map(|(buffer, count)| (String::from_utf8(buffer).unwrap(), count))
                .collect(),
            log_count: state.log_count,
        }
    }

    /// The message of type 9 of PRN 137 with a time of week and a PRN.
    fn sent(tow: i32, prn: u8) -> SbasMessage {
        SbasMessage {
            tow,
            prn,
            ..message(TYPE_9[0])
        }
    }

    /// The times of week of the lines of a log.
    fn log_tows(log: &str) -> Vec<i32> {
        log.lines()
            .map(|line| line[5..11].trim().parse().unwrap())
            .collect()
    }

    // Expected values below are worked by hand from the RTKLIB-EX source (read), unless
    // a test names a known difference; there is no C check of these single rules.

    #[test]
    fn the_screen_has_dttol_and_no_interval() {
        // The screen has a tolerance of 0.025 s whatever the option tolerance, and no
        // interval.
        let mut options = options(304);
        options.start = Some(at(108_000.02));
        options.end = Some(at(108_010.0));
        options.interval = Some(2.0);
        options.tolerance = 0.005;
        let messages = [108_000, 108_001, 108_010, 108_011].map(|tow| sent(tow, 137));
        let found = run(&options, &[], true, &messages);
        assert_eq!(log_tows(&found.log), [108_000, 108_001, 108_010]);
        options.start = Some(at(108_000.03));
        let found = run(&options, &[], true, &messages[..1]);
        assert!(found.log.is_empty());
    }

    #[test]
    fn the_screen_comes_before_the_guard() {
        // The screen returns first; only a message that passes it sets the guard.
        let mut options = options(304);
        options.end = Some(at(108_050.0));
        let found = run(
            &options,
            &[],
            true,
            &[sent(108_060, 137), sent(108_040, 137)],
        );
        assert_eq!(log_tows(&found.log), [108_040]);
    }

    #[test]
    fn the_guard_drops_an_earlier_message_also_after_an_excluded_one() {
        // The guard comes before the exclusion. An equal time is no duplicate.
        let mut options = options(304);
        options.excluded = vec![Satellite::new(System::Sbas, 129).unwrap()];
        let messages = [
            sent(108_010, 137),
            sent(108_000, 137),
            sent(108_020, 129),
            sent(108_015, 137),
            sent(108_021, 137),
            sent(108_021, 137),
        ];
        let found = run(&options, &[], true, &messages);
        assert_eq!(log_tows(&found.log), [108_010, 108_021, 108_021]);
    }

    #[test]
    fn the_guard_uses_the_option_tolerance() {
        // A message earlier than the last one by more than the option tolerance is a
        // duplicate: with a tolerance of 1.5 s a message 1 s before the last one is
        // none.
        let mut options = options(304);
        options.tolerance = 1.5;
        let found = run(
            &options,
            &[],
            true,
            &[sent(108_010, 137), sent(108_009, 137)],
        );
        assert_eq!(log_tows(&found.log), [108_010, 108_009]);
        options.tolerance = 0.005;
        let found = run(
            &options,
            &[],
            true,
            &[sent(108_010, 137), sent(108_009, 137)],
        );
        assert_eq!(log_tows(&found.log), [108_010]);
    }

    #[test]
    fn a_prn_outside_both_ranges_gives_nothing() {
        // PRN 120 to 158 and 183 to 191 only.
        let options = options(304);
        let prns = [119, 159, 182, 192, 120, 158];
        let messages = prns.map(|prn| sent(108_024, prn));
        let found = run(&options, &[], true, &messages);
        let logged: Vec<&str> = found.log.lines().map(|line| &line[12..15]).collect();
        assert_eq!(logged, ["120", "158"]);
    }

    #[test]
    fn a_qzss_l1s_message_has_a_log_line_and_no_record() {
        // The log keeps the PRN of the message; the satellite is QZSS, so the store
        // gives no record.
        let options = options(304);
        let found = run(&options, &[NavFileKind::Mixed], true, &[sent(108_024, 183)]);
        assert!(found.log.starts_with("1481 108024 183  9 : "));
        assert_eq!(found.navigation[0].1, 0);
        // The QZSS satellite of PRN 183 is 193: excluded, no line.
        let mut excluded = options.clone();
        excluded.excluded = vec![Satellite::new(System::Qzss, 193).unwrap()];
        let found = run(
            &excluded,
            &[NavFileKind::Mixed],
            true,
            &[sent(108_024, 183)],
        );
        assert!(found.log.is_empty());
    }

    #[test]
    fn the_log_needs_no_sbas_system() {
        // The log line is written before the system test.
        let message = sent(108_024, 137);
        let mut options = options(304);
        options.systems = vec![System::Gps];
        let found = run(&options, &[NavFileKind::Mixed], true, &[message]);
        assert_eq!((found.log_count, found.navigation[0].1), (1, 0));
        options.systems = vec![System::Gps, System::Sbas];
        let found = run(&options, &[NavFileKind::Mixed], true, &[message]);
        assert_eq!((found.log_count, found.navigation[0].1), (1, 1));
    }

    #[test]
    fn records_go_to_the_file_of_the_version() {
        // Up to version 2.99 the record goes to the SBAS file; version 3 takes it into
        // the mixed file.
        let message = sent(108_024, 137);
        let both = [NavFileKind::Mixed, NavFileKind::Sbas];
        let found = run(&options(211), &both, false, &[message]);
        assert_eq!(found.navigation[0].1, 0);
        assert_eq!(found.navigation[1].1, 1);
        assert!(found.navigation[1].0.starts_with("37 "));
        let found = run(&options(304), &both, false, &[message]);
        assert_eq!(found.navigation[0].1, 1);
        assert_eq!(found.navigation[1].1, 0);
        assert!(found.navigation[0].0.starts_with("S37 "));
        // No output of the kind: no text and no count.
        let found = run(&options(304), &[NavFileKind::Sbas], false, &[message]);
        assert_eq!(found.navigation[0].1, 0);
        let found = run(&options(211), &[NavFileKind::Mixed], false, &[message]);
        assert_eq!(found.navigation[0].1, 0);
    }

    /// A log whose every write fails.
    struct FailingLog;

    impl io::Write for FailingLog {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("no space"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_write_error_of_the_log_is_an_error() {
        // Known difference KD-CW2 (module doc of `convert::write`): C ignores a write
        // error of the log and goes on; here it is an error, so the error assert differs
        // from C. Expected values follow the rule of this crate.
        let mut state = SbasState::default();
        let mut log = FailingLog;
        let found = convert_sbas(
            &options(304),
            &mut [],
            Some(&mut log),
            &mut state,
            &sent(108_010, 137),
        );
        assert!(matches!(found, Err(Error::Io(_))));
        assert_eq!(state.log_count, 0);
    }

    #[test]
    fn the_log_count_needs_an_open_log() {
        // With the log open: a line and a count; the record does not depend on it.
        let found = run(
            &options(304),
            &[NavFileKind::Mixed],
            false,
            &[sent(108_024, 137)],
        );
        assert_eq!((found.log_count, found.navigation[0].1), (0, 1));
    }

    #[test]
    fn the_result_says_whether_a_record_entered_the_store() {
        // The result is true only for a new record.
        fn send(options: &ConvertOptions, state: &mut SbasState, message: &SbasMessage) -> bool {
            convert_sbas(options, &mut [], None, state, message).unwrap()
        }
        let options = options(304);
        let first = sent(108_024, 137);
        let mut state = SbasState::default();
        assert!(send(&options, &mut state, &first));
        // The same ephemeris one second later: the same `t0`, no new record.
        assert!(!send(&options, &mut state, &sent(108_025, 137)));
        assert_eq!(state.records().len(), 1);
        // Dropped by the screen or by the system test.
        let mut late = options.clone();
        late.end = Some(at(108_000.0));
        assert!(!send(&late, &mut SbasState::default(), &first));
        let mut gps = options.clone();
        gps.systems = Vec::from([System::Gps]);
        assert!(!send(&gps, &mut SbasState::default(), &first));
    }
}
