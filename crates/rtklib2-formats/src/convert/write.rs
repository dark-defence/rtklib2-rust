// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Pass 2 of the converter: writes the observation and navigation records of the RINEX
//! files after the scan of pass 1.
//!
//! C: the second part of `convrnx_s` (`src/convrnx.c:1340-1432`) with `convobs`
//! (`src/convrnx.c:1038-1098`), `convnav` (`src/convrnx.c:1100-1192`), `save_slips`
//! (`src/convrnx.c:1001-1008`), `rest_slips` (`src/convrnx.c:1010-1020`), `cmpobs`
//! (`src/convrnx.c:1032-1036`), `write_header` (`src/convrnx.c:871-884`) and `closefile`
//! (`src/convrnx.c:917-933`).
//!
//! Known differences from C:
//!
//! - KD-CW1. No SBAS navigation records. C writes the SBAS ephemeris of an SBAS message
//!   of type 9 (`convsbs`, `src/convrnx.c:1230-1240`; the SBAS branch of `convnav`,
//!   `src/convrnx.c:1142-1151`). The library decodes no SBAS message, so pass 2 writes
//!   none. The count of records is lower by the number that C writes for SBAS.
//! - KD-CW2. A write error of an output stops pass 2 with [`crate::Error::Io`]. C ignores the
//!   errors of `fprintf` and goes on.
//!
//! An input that cannot be opened is an error, as in pass 1 (KD-CS1 of
//! [`crate::convert::scan`]); C skips it (`src/convrnx.c:1402`).

use std::collections::BTreeSet;
use std::io;

use rtklib2_core::ephemeris::max_toe_difference;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use super::input::slot;
use super::options::{ConvertOptions, InputFormat};
use super::screen::screent;
use crate::Error;
use crate::navmsg::NavEvent;
use crate::rinex::{NavFileKind, NavHeader, write_ephemeris, write_glonass_ephemeris};
use crate::ubx::rawx::LLI_SLIP;

/// The slips that wait for the next written epoch: the satellite and the slot of the
/// signal. C: `str->slips[sat-1][j]`.
#[derive(Default)]
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) struct Slips(BTreeSet<(Satellite, usize)>);

/// Keeps the slip bit of every signal of the epoch. C: `save_slips`,
/// `src/convrnx.c:1001-1008`: a signal with `LLI_SLIP` sets the flag of its slot.
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) fn save_slips(slips: &mut Slips, format: InputFormat, epoch: &ObsEpoch) {
    for satellite in &epoch.satellites {
        let system = satellite.satellite.system();
        for signal in &satellite.signals {
            if signal.lli & LLI_SLIP == 0 {
                continue;
            }
            if let Some(slot) = slot(format, system, signal.code) {
                slips.0.insert((satellite.satellite, slot));
            }
        }
    }
}

/// Sets the slip bit on the signals that have a waiting flag and a phase, and removes the
/// flag. C: `rest_slips`, `src/convrnx.c:1010-1020`: `L!=0.0` (here a phase that is
/// there; the decoders give `None` for 0.0).
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) fn restore_slips(slips: &mut Slips, format: InputFormat, epoch: &mut ObsEpoch) {
    for satellite in &mut epoch.satellites {
        let system = satellite.satellite.system();
        for signal in &mut satellite.signals {
            if signal.phase.is_none() {
                continue;
            }
            let Some(slot) = slot(format, system, signal.code) else {
                continue;
            };
            if slips.0.remove(&(satellite.satellite, slot)) {
                signal.lli |= LLI_SLIP;
            }
        }
    }
}

/// Sorts the satellites of an epoch by the satellite number of C. C: `cmpobs`,
/// `src/convrnx.c:1032-1036`, in `qsort` of `convobs` (`src/convrnx.c:1083-1085`); the
/// order of [`Satellite`] is the order of `satno` (`src/rtkcmn.c:398-430`). A satellite
/// occurs once in an epoch, so the order is complete.
pub(crate) fn sort_satellites(epoch: &mut ObsEpoch) {
    epoch
        .satellites
        .sort_by_key(|satellite| satellite.satellite);
}

/// The kind of navigation file that takes the records of a system, for a RINEX version.
/// C: the branches of `convnav`, `src/convrnx.c:1126-1191`, with `sep_nav` true for
/// version 2 (`src/convrnx.c:1104`) and false for version 3 (`convbin` never sets
/// `-rt`/`sep_nav`): one file for every system, or one file for each system. No SBAS
/// file: KD-CW1.
#[cfg_attr(not(test), expect(dead_code))]
fn navigation_kind(version: u16, system: System) -> Option<NavFileKind> {
    const LAST_VERSION_2: u16 = 299;
    if system == System::Sbas {
        return None;
    }
    if version > LAST_VERSION_2 {
        return Some(NavFileKind::Mixed);
    }
    Some(match system {
        System::Gps => NavFileKind::Mixed,
        System::Glonass => NavFileKind::Glonass,
        System::Galileo => NavFileKind::Galileo,
        System::Qzss => NavFileKind::Qzss,
        System::BeiDou => NavFileKind::BeiDou,
        System::Navic => NavFileKind::NavIc,
        _ => return None,
    })
}

/// An open navigation output of pass 2: its kind, its header and the count of records.
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) struct NavTarget<'a> {
    pub(crate) kind: NavFileKind,
    pub(crate) header: NavHeader,
    pub(crate) sink: &'a mut dyn io::Write,
    /// C `n[i]`: records that went to the writer, also one that it left out.
    pub(crate) count: usize,
}

/// Writes the record of a navigation event to the output of its kind. C: `convnav`,
/// `src/convrnx.c:1100-1192`.
///
/// `time` is the time of the input (C `str->time`, `None` is time 0). Other events than
/// an ephemeris write nothing (C `convnav` has no branch for the ionosphere). A system
/// that is not in the options, an excluded satellite and a record that the time window
/// refuses write nothing (`src/convrnx.c:1111-1124`). The window starts at the start
/// time minus the largest `toe` difference of the system (`src/convrnx.c:1113-1124`)
/// and has no interval. A record that the writer leaves out still counts
/// (`src/convrnx.c:1128-1129` and the same lines of each branch); an output of the kind
/// that is not open writes and counts nothing.
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) fn convert_navigation(
    options: &ConvertOptions,
    targets: &mut [NavTarget<'_>],
    time: Option<Time>,
    event: &NavEvent,
) -> Result<(), Error> {
    let satellite = match event {
        NavEvent::Ephemeris(record) => record.satellite,
        NavEvent::GlonassEphemeris(record) => record.satellite,
        _ => return Ok(()),
    };
    let system = satellite.system();
    if !options.systems.contains(&system) || options.excluded.contains(&satellite) {
        return Ok(());
    }
    let window_start = options
        .start
        .map(|start| start - max_toe_difference(system));
    let in_window = match time {
        Some(time) => screent(time, window_start, options.end, None),
        None => window_start.is_none(), // C time 0 is before any start
    };
    if !in_window {
        return Ok(());
    }
    let Some(kind) = navigation_kind(options.version, system) else {
        return Ok(());
    };
    let Some(target) = targets.iter_mut().find(|target| target.kind == kind) else {
        return Ok(());
    };
    let mut text = String::new();
    match event {
        NavEvent::Ephemeris(record) => write_ephemeris(&mut text, &target.header, record)?,
        NavEvent::GlonassEphemeris(record) => {
            write_glonass_ephemeris(&mut text, &target.header, record)?
        }
        _ => return Ok(()),
    };
    target.sink.write_all(text.as_bytes())?;
    target.count += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris};
    use rtklib2_core::obs::{SatObs, SignalObs};
    use rtklib2_core::sat::System;
    use rtklib2_core::signal::Code;
    use rtklib2_core::time::Time;

    use super::*;
    use crate::navmsg::glonass::GlonassNav;
    use crate::navmsg::gps_lnav::GpsLnav;
    use crate::navmsg::gps_lnav::tests::{now, sample_words};

    fn sat(system: System, prn: u8) -> Satellite {
        Satellite::new(system, prn).unwrap()
    }

    fn signal(code: Code, phase: Option<f64>, lli: u8) -> SignalObs {
        SignalObs {
            code,
            pseudorange: Some(2.0e7),
            phase,
            doppler: None,
            snr: None,
            lli,
        }
    }

    fn epoch(satellites: Vec<SatObs>) -> ObsEpoch {
        ObsEpoch {
            time: Time::from_gps_week(1481, 100.0).unwrap(),
            satellites,
            code_selection: None,
        }
    }

    fn one(satellite: Satellite, signals: Vec<SignalObs>) -> SatObs {
        SatObs { satellite, signals }
    }

    #[test]
    fn restore_sets_the_slip_only_on_a_phase() {
        // `save_slips` sets the flag of a slot with `LLI_SLIP` (`src/convrnx.c:1005-1006`);
        // `rest_slips` needs `L!=0.0` and clears the flag (`src/convrnx.c:1015-1017`).
        // Slot of GPS L1 C is 0, of L2 L is 1.
        let g05 = sat(System::Gps, 5);
        let mut slips = Slips::default();
        let format = InputFormat::Ubx;
        save_slips(
            &mut slips,
            format,
            &epoch(vec![one(g05, vec![signal(Code::L1C, Some(1.0), LLI_SLIP)])]),
        );
        // next epoch: phase on slot 0 gets the bit, a flag on slot 1 does not mark slot 0
        let mut next = epoch(vec![one(
            g05,
            vec![
                signal(Code::L1C, Some(1.0), 0),
                signal(Code::L2L, Some(1.0), 0),
            ],
        )]);
        restore_slips(&mut slips, format, &mut next);
        let lli: Vec<u8> = next.satellites[0].signals.iter().map(|s| s.lli).collect();
        assert_eq!(lli, [LLI_SLIP, 0]);
        // third epoch: the flag is gone
        let mut third = epoch(vec![one(g05, vec![signal(Code::L1C, Some(1.0), 0)])]);
        restore_slips(&mut slips, format, &mut third);
        assert_eq!(third.satellites[0].signals[0].lli, 0);
        // a flag on a signal with no phase stays until an epoch with a phase
        save_slips(
            &mut slips,
            format,
            &epoch(vec![one(g05, vec![signal(Code::L2L, Some(1.0), LLI_SLIP)])]),
        );
        let mut no_phase = epoch(vec![one(g05, vec![signal(Code::L2L, None, 0)])]);
        restore_slips(&mut slips, format, &mut no_phase);
        assert_eq!(no_phase.satellites[0].signals[0].lli, 0);
        let mut with_phase = epoch(vec![one(g05, vec![signal(Code::L2L, Some(1.0), 0)])]);
        restore_slips(&mut slips, format, &mut with_phase);
        assert_eq!(with_phase.satellites[0].signals[0].lli, LLI_SLIP);
    }

    #[test]
    fn sort_satellites_follows_the_c_numbers() {
        // `satno` order (`src/rtkcmn.c:398-430`): GPS, GLONASS, Galileo, QZSS, BeiDou,
        // NavIC, SBAS; `cmpobs` compares `sat` (`src/convrnx.c:1032-1036`)
        let order = [
            (System::Sbas, 129),
            (System::BeiDou, 1),
            (System::Gps, 18),
            (System::Navic, 1),
            (System::Galileo, 5),
            (System::Qzss, 193),
            (System::Glonass, 1),
        ];
        let mut input = epoch(
            order
                .iter()
                .map(|&(system, prn)| one(sat(system, prn), Vec::new()))
                .collect(),
        );
        sort_satellites(&mut input);
        let found: Vec<(System, u8)> = input
            .satellites
            .iter()
            .map(|s| (s.satellite.system(), s.satellite.prn()))
            .collect();
        assert_eq!(
            found,
            [
                (System::Gps, 18),
                (System::Glonass, 1),
                (System::Galileo, 5),
                (System::Qzss, 193),
                (System::BeiDou, 1),
                (System::Navic, 1),
                (System::Sbas, 129),
            ]
        );
    }

    /// The GPS record of the sample words for a satellite of another system too: the
    /// writer takes the system from the satellite.
    fn kepler_record(system: System, prn: u8) -> Ephemeris {
        let gps = sat(System::Gps, prn);
        let (sf1, sf2, sf3, _) = sample_words();
        let mut decoder = GpsLnav::new();
        decoder.push(gps, &sf1, now());
        decoder.push(gps, &sf2, now());
        match decoder.push(gps, &sf3, now()) {
            Some(NavEvent::Ephemeris(record)) => Ephemeris {
                satellite: sat(system, prn),
                ..record
            },
            other => panic!("expected an ephemeris, got {other:?}"),
        }
    }

    fn glonass_record() -> GlonassEphemeris {
        let satellite = sat(System::Glonass, 5);
        let mut decoder = GlonassNav::new();
        let mut found = None;
        for words in crate::navmsg::glonass::tests::sample_words(5) {
            found = decoder.push(satellite, &words, 0, now());
        }
        match found {
            Some(NavEvent::GlonassEphemeris(record)) => record,
            other => panic!("expected a GLONASS ephemeris, got {other:?}"),
        }
    }

    fn options(version: u16) -> ConvertOptions {
        ConvertOptions {
            version,
            ..ConvertOptions::default()
        }
    }

    /// Texts and counts that `convert_navigation` gives for one event, with one output
    /// for each kind.
    fn run(
        options: &ConvertOptions,
        kinds: &[NavFileKind],
        time: Option<Time>,
        event: &NavEvent,
    ) -> Vec<(NavFileKind, usize, usize)> {
        let mut buffers: Vec<Vec<u8>> = kinds.iter().map(|_| Vec::new()).collect();
        let mut targets: Vec<NavTarget<'_>> = kinds
            .iter()
            .zip(buffers.iter_mut())
            .map(|(&kind, buffer)| {
                let mut header = NavHeader::new(options.version, kind);
                header.systems = options.systems.clone();
                NavTarget {
                    kind,
                    header,
                    sink: buffer,
                    count: 0,
                }
            })
            .collect();
        convert_navigation(options, &mut targets, time, event).unwrap();
        let counts: Vec<usize> = targets.iter().map(|target| target.count).collect();
        drop(targets);
        kinds
            .iter()
            .zip(buffers)
            .zip(counts)
            .map(|((&kind, buffer), count)| (kind, buffer.len(), count))
            .collect()
    }

    #[test]
    fn the_window_of_a_record_depends_on_the_system() {
        // `ts` minus `dtoe` of the system, `screent` with `DTTOL` 0.025
        // (`src/convrnx.c:1113-1124`, `src/rtkcmn.c:3147-3149`); one pair at 0.024 and
        // 0.026 s for each system.
        let start = now() + 36_000.0;
        let mut options = options(304);
        options.start = Some(start);
        let kinds = [NavFileKind::Mixed];
        let cases = [
            (NavEvent::Ephemeris(kepler_record(System::Gps, 5)), 7200.0),
            (NavEvent::GlonassEphemeris(glonass_record()), 1800.0),
            (
                NavEvent::Ephemeris(kepler_record(System::Galileo, 11)),
                14_400.0,
            ),
            (
                NavEvent::Ephemeris(kepler_record(System::BeiDou, 7)),
                21_600.0,
            ),
        ];
        for (event, difference) in cases {
            let at = |offset: f64| Some(start - difference - offset);
            let inside = run(&options, &kinds, at(0.024), &event);
            assert!(inside[0].1 > 0 && inside[0].2 == 1, "{difference} inside");
            let outside = run(&options, &kinds, at(0.026), &event);
            assert_eq!((outside[0].1, outside[0].2), (0, 0), "{difference} outside");
        }
        // no start time: every time is in the window; time 0 of C passes only without
        // a start time
        let event = NavEvent::Ephemeris(kepler_record(System::Gps, 5));
        let free = ConvertOptions {
            version: 304,
            ..ConvertOptions::default()
        };
        assert_eq!(run(&free, &kinds, Some(now()), &event)[0].2, 1);
        assert_eq!(run(&free, &kinds, None, &event)[0].2, 1);
        assert_eq!(run(&options, &kinds, None, &event)[0].2, 0);
    }

    #[test]
    fn records_go_to_the_file_of_the_version() {
        // `sep_nav` is true up to version 2.99 (`src/convrnx.c:1104`): GPS to `ofp[1]`,
        // GLONASS to `ofp[2]`; version 3 takes every system into `ofp[1]`
        // (`src/convrnx.c:1126-1191`).
        let gps = NavEvent::Ephemeris(kepler_record(System::Gps, 5));
        let glonass = NavEvent::GlonassEphemeris(glonass_record());
        let both = [NavFileKind::Mixed, NavFileKind::Glonass];
        let counts = |options: &ConvertOptions, kinds: &[NavFileKind], event: &NavEvent| {
            let found = run(options, kinds, Some(now()), event);
            found.iter().map(|row| row.2).collect::<Vec<_>>()
        };
        let old = options(211);
        assert_eq!(counts(&old, &both, &gps), [1, 0]);
        assert_eq!(counts(&old, &both, &glonass), [0, 1]);
        let new = options(304);
        assert_eq!(counts(&new, &[NavFileKind::Mixed], &gps), [1]);
        assert_eq!(counts(&new, &[NavFileKind::Mixed], &glonass), [1]);
        // no output of the kind: no text, no count
        assert_eq!(counts(&old, &[NavFileKind::Mixed], &glonass), [0]);
        assert!(run(&new, &[], Some(now()), &gps).is_empty());
        // an excluded satellite and a system that is not in the options (`1111`)
        let mut excluded = options(304);
        excluded.excluded = vec![sat(System::Gps, 5)];
        assert_eq!(counts(&excluded, &[NavFileKind::Mixed], &gps), [0]);
        let mut only_glonass = options(304);
        only_glonass.systems = vec![System::Glonass];
        assert_eq!(counts(&only_glonass, &[NavFileKind::Mixed], &gps), [0]);
        assert_eq!(counts(&only_glonass, &[NavFileKind::Mixed], &glonass), [1]);
    }

    #[test]
    fn a_record_that_the_writer_leaves_out_counts() {
        // The Galileo file of version 2.11 has no records (gate of `write_ephemeris`,
        // `Ok(false)`); C counts the call all the same (`src/convrnx.c:1128-1129` and the
        // same lines of each branch).
        let event = NavEvent::Ephemeris(kepler_record(System::Galileo, 11));
        let options = options(211);
        let found = run(&options, &[NavFileKind::Galileo], Some(now()), &event);
        assert_eq!(found, [(NavFileKind::Galileo, 0, 1)]);
    }
}
