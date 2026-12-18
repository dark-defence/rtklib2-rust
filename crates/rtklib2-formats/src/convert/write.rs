// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Pass 2 of the converter: writes the observation and navigation records of the RINEX
//! files and the SBAS message log after the scan of pass 1.
//!
//! C: the second part of `convrnx_s` (`src/convrnx.c:1340-1432`) with `convobs`
//! (`src/convrnx.c:1038-1098`), `convnav` (`src/convrnx.c:1100-1192`), `convsbs`
//! (`src/convrnx.c:1194-1241`), `save_slips` (`src/convrnx.c:1001-1008`), `rest_slips`
//! (`src/convrnx.c:1010-1020`), `cmpobs` (`src/convrnx.c:1032-1036`), `resolve_halfc`
//! (`src/convrnx.c:730-754`), `write_header` (`src/convrnx.c:871-884`) and `closefile`
//! (`src/convrnx.c:917-933`).
//!
//! Known differences from C:
//!
//! - KD-C1: headers are written once with final values. C rewrites them at close
//!   (`src/convrnx.c:917-933`); fewer final GLONASS channels can shorten header
//!   (`src/rinex.c:2183-2206`) and leave stale header bytes before observations.
//!   This writer keeps one clean header and the full observation body.
//! - KD-CW5: generic SBAS `Ephemeris` events from RTCM 1019 are skipped by
//!   navigation writing and approximate-position storage. C initializes `nav.seph`
//!   NULL with zero records (`src/rtcm.c:108`, `118`), then dereferences it in
//!   `convnav` (`src/convrnx.c:1142-1148`). This source-read undefined C path has
//!   no output oracle. UBX SBAS-message decoding keeps its existing path.
//! - KD-CW2. A write error of an output, also of the SBAS log, stops pass 2 with
//!   [`crate::Error::Io`]. C ignores the errors of `fprintf` and goes on.
//! - KD-CW3. With [`ConvertOptions::sort_satellites`] the time mark record holds the mark
//!   of the last UBX-TIM-TM2 message, as without the option. C keeps the mark in the first
//!   slot of the observation data and the sort moves it with its satellite
//!   (`src/rcv/ublox.c:1351-1355`, `src/convrnx.c:1083-1085`), so C writes the mark of an
//!   older message or none.
//! - KD-CW4. With [`ConvertOptions::half_cycle`] a signal that the receiver sent with no
//!   phase keeps no phase. C adds or subtracts half a cycle also for such a signal when
//!   it lies in a span that the receiver resolved later with half a cycle added or
//!   subtracted, and writes a phase of +0.500 or -0.500 cycles where the run without the
//!   option has a blank (`src/convrnx.c:743-748`: no test that a phase is there). The
//!   flags are as in C.
//!
//! The time of an SBAS message, so the time of week of its log line and the `tof` of its
//! record, comes from the decoder: KD-UD1 of [`crate::ubx::decoder`].
//!
//! An input that cannot be opened is an error, as in pass 1 (KD-CS1 of
//! [`crate::convert::scan`]); C skips it (`src/convrnx.c:1402`).
//! Required UBX fragments follow KD-CI2 of [`crate::convert`]; rejected-frame search
//! follows KD-UF1 of [`crate::ubx`].

use std::collections::BTreeSet;
use std::io;

use rtklib2_core::ephemeris::max_toe_difference;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use super::halfc::HalfCycles;
use super::input::{InputStream, slot};
use super::options::{ConvertInput, ConvertOptions, InputFormat};
use super::sbas::{SbasState, convert_sbas};
use super::scan::ScanResult;
use super::screen::{is_handover_duplicate, reached_end, screen_time, screent};
use super::stations::StationList;
use crate::Error;
use crate::navmsg::NavEvent;
use crate::raw::{RawEvent, TimeMark};
use crate::rinex::header_text::VERSION_2_LAST;
use crate::rinex::write_obs::write_obs_station_event;
use crate::rinex::{
    NavFileKind, NavHeader, ObsHeader, write_ephemeris, write_glonass_ephemeris, write_nav_header,
    write_obs_epoch_with_mark, write_obs_header,
};
use crate::ubx::rawx::LLI_SLIP;

/// The slips that wait for the next written epoch: the satellite and the slot of the
/// signal. C: `str->slips[sat-1][j]`.
#[derive(Default)]
pub(crate) struct Slips(BTreeSet<(Satellite, usize)>);

/// Keeps the slip bit of every signal of the epoch. C: `save_slips`,
/// `src/convrnx.c:1001-1008`: a signal with `LLI_SLIP` sets the flag of its slot.
pub(crate) fn save_slips(slips: &mut Slips, format: InputFormat, epoch: &ObsEpoch) {
    for satellite in &epoch.satellites {
        let system = satellite.satellite.system();
        for signal in &satellite.signals {
            if signal.lli & LLI_SLIP == 0 {
                continue;
            }
            if let Some(slot) = slot(format, system, signal) {
                slips.0.insert((satellite.satellite, slot));
            }
        }
    }
}

/// Sets the slip bit on the signals that have a waiting flag and a phase, and removes the
/// flag. C: `rest_slips`, `src/convrnx.c:1010-1020`: `L!=0.0` (here a phase that is
/// there; the decoders give `None` for 0.0).
pub(crate) fn restore_slips(slips: &mut Slips, format: InputFormat, epoch: &mut ObsEpoch) {
    for satellite in &mut epoch.satellites {
        let system = satellite.satellite.system();
        for signal in &mut satellite.signals {
            if signal.phase.is_none() {
                continue;
            }
            let Some(slot) = slot(format, system, signal) else {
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

/// The outputs of pass 2. Build it with [`RinexOutputs::new`] and set the fields.
///
/// C: `ofp[0]` (observation), `ofp[1]` to `ofp[7]` (navigation) and `ofp[8]` (SBAS message
/// log) of `convrnx_s`. The program opens the files (and names them; that is not the work of
/// this module); an output that is not given is not written, as C does for a file name that
/// is empty.
#[non_exhaustive]
#[derive(Default)]
pub struct RinexOutputs<'a> {
    /// The observation file; `None`: none.
    pub observation: Option<&'a mut dyn io::Write>,
    /// The navigation files with their kind. A kind occurs at most once.
    pub navigation: Vec<(NavFileKind, &'a mut dyn io::Write)>,
    /// The SBAS message log (C `ofp[8]`, `-s`): one line for each SBAS message that passes
    /// the screen, the hand-over guard, the PRN test and the exclusion of `convsbs`
    /// (`src/convrnx.c:1204-1228`); line of `sbsoutmsg` (`src/sbas.c:593-602`). `None`:
    /// none.
    pub sbas_log: Option<&'a mut dyn io::Write>,
}

impl<'a> RinexOutputs<'a> {
    /// No output.
    pub fn new() -> RinexOutputs<'a> {
        RinexOutputs::default()
    }
}

/// The counts of the records that pass 2 wrote. C: `n[0]` to `n[8]` of `convrnx_s`.
///
/// A count of 0 is a file that C removes (`src/convrnx.c:1429-1431`); the removal is the
/// work of the program.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WriteCounts {
    /// C `n[0]`: the epochs that passed the guard and the screen, also one for which
    /// the writer wrote no satellite.
    pub observation: usize,
    /// C `n[1]` to `n[7]`, in the order of [`RinexOutputs::navigation`]: the records that
    /// went to the writer, also one that the writer left out.
    pub navigation: Vec<usize>,
    /// C `n[8]`: the lines of the SBAS message log; 0 when there is no log.
    pub sbas_log: usize,
    /// C `n[10]` (status letter `T`, `src/convrnx.c:1088-1090`): the epochs that went to
    /// the writer with the event flag 5, also when the writer wrote no record (mark more
    /// than 60 s from the epoch, no satellite written, or the flag that pass 1 left).
    pub time_marks: usize,
}

/// The time mark that waits for the next epoch. C keeps it in `raw->obs`: the event
/// flag, and the event time and the time valid bit of the first slot
/// (`src/rcv/ublox.c:1351-1357`).
#[derive(Default)]
struct MarkState {
    /// C `obs.flag` 5.
    flag: bool,
    /// The last mark with a falling edge; `None` is the event time 0 of `init_raw`
    /// (`src/rcvraw.c:1356`).
    mark: Option<TimeMark>,
    /// C count of event epochs, status letter `T` (`src/convrnx.c:1088-1090`).
    count: usize,
}

/// The state of the observation output: the slips that wait, the time of the last epoch
/// for the guard of a hand-over (`tend`), the count and the time mark that waits.
#[derive(Default)]
struct ObsState {
    slips: Slips,
    guard: Option<Time>,
    count: usize,
    marks: MarkState,
    station_id: Option<u16>,
}

#[derive(Default)]
struct EpochMetadata<'a> {
    half_cycles: Option<&'a HalfCycles>,
    station: Option<(u16, Time, &'a StationList)>,
}

/// Writes one epoch to the observation file. C: `convobs`, `src/convrnx.c:1038-1098`:
/// an epoch with no satellite is skipped (`1046`), a hand-over duplicate is skipped before
/// it moves the guard time (`1051-1052`), the guard time is set before the screen
/// (`1052`), the slips are saved before the screen and restored after it (`1055-1060`),
/// the half cycles are resolved with the option (`1078-1081`), the satellites are sorted
/// with the option (`1083-1085`) and the count grows for every epoch that is written
/// (`1097`). With the event flag set, the epoch goes to the writer with the time mark, and
/// the count of event epochs grows, also when the writer writes no record (`1087-1092`).
fn convert_epoch(
    options: &ConvertOptions,
    format: InputFormat,
    header: &ObsHeader,
    state: &mut ObsState,
    sink: &mut dyn io::Write,
    metadata: EpochMetadata<'_>,
    mut epoch: ObsEpoch,
) -> Result<(), Error> {
    if epoch.satellites.is_empty() {
        return Ok(());
    }
    if is_handover_duplicate(epoch.time, state.guard, options.tolerance) {
        return Ok(());
    }
    state.guard = Some(epoch.time);
    save_slips(&mut state.slips, format, &epoch);
    if !screen_time(
        epoch.time,
        options.start,
        options.end,
        options.interval,
        options.tolerance,
    ) {
        return Ok(());
    }
    restore_slips(&mut state.slips, format, &mut epoch);
    if let Some((id, time, stations)) = metadata.station
        && state.station_id != Some(id)
    {
        if state.station_id.is_some() {
            let metadata = stations.event_header(id, time, header);
            let mut text = String::new();
            write_obs_station_event(&mut text, header.version, metadata.as_ref(), id)?;
            sink.write_all(text.as_bytes())?;
            for satellite in &mut epoch.satellites {
                for signal in &mut satellite.signals {
                    if signal.phase.is_some() {
                        signal.lli |= LLI_SLIP;
                    }
                }
            }
        }
        state.station_id = Some(id);
    }
    if let Some(half_cycles) = metadata.half_cycles {
        half_cycles.resolve(format, &mut epoch); // src/convrnx.c:1078-1081
    }
    if options.sort_satellites {
        sort_satellites(&mut epoch);
    }
    let mut text = String::new();
    let mark = state.marks.mark.filter(|_| state.marks.flag);
    write_obs_epoch_with_mark(&mut text, header, &epoch, mark.as_ref())?;
    sink.write_all(text.as_bytes())?;
    if state.marks.flag {
        state.marks.count += 1;
        state.marks.flag = false;
    }
    state.count += 1;
    Ok(())
}

/// Writes the headers of the outputs. C: `write_header`, `src/convrnx.c:871-884`. The
/// headers have their final values from pass 1, so no header is written again at the
/// end (C `closefile`, `src/convrnx.c:917-933`, rewinds the file for that). A navigation
/// header that the writer leaves out (`Ok(false)`) writes nothing.
fn write_headers(
    scan: &ScanResult,
    observation: Option<&mut (dyn io::Write + '_)>,
    targets: &mut [NavTarget<'_>],
) -> Result<(), Error> {
    if let Some(sink) = observation {
        let mut text = String::new();
        write_obs_header(&mut text, &scan.obs_header)?;
        sink.write_all(text.as_bytes())?;
    }
    for target in targets {
        let mut text = String::new();
        write_nav_header(&mut text, &target.header)?;
        target.sink.write_all(text.as_bytes())?;
    }
    Ok(())
}

/// Pass 2: writes the headers, then the observation and navigation records of the inputs
/// to the outputs. C: the second part of `convrnx_s`, `src/convrnx.c:1340-1432`.
///
/// `inputs` and `scan` are those of pass 1 ([`scan`](super::scan::scan)); the options and
/// the format are the ones of that call. The inputs that had no data in pass 1 are not
/// read (`src/convrnx.c:1399`). The decoder starts with the first time of pass 1
/// ([`ScanResult::first_time`], C `str->tstart`, `src/convrnx.c:1357`) and goes through
/// each input to its end or to the end time, by the stream time (`src/convrnx.c:1408`;
/// KD-CI1 of `convert/input.rs`); the next input goes on with the state of the decoder.
/// SBAS messages that pass the tests of `convsbs` (see [`RinexOutputs::sbas_log`]) give a
/// line in that log and, for a new ephemeris of message type 9, a record in the
/// navigation file of the version (C `convsbs`, `src/convrnx.c:1194-1241`). After a write
/// error the outputs hold the text written so far; at the end they are flushed. The
/// counts say which files C removes (see [`WriteCounts`]).
///
/// A UBX-TIM-TM2 time mark goes to the writer with the next epoch that passes the guard
/// and the screen (C `obs.flag`, `src/rcv/ublox.c:1351-1357`, `src/convrnx.c:1087-1092`);
/// pass 2 starts with the flag that pass 1 left (`src/convrnx.c:1371-1372`).
///
/// # Errors
///
/// [`Error::NavFileKind`] before anything is written when two navigation outputs have
/// the same kind. KD-CS1 of [`scan`](super::scan::scan) and KD-CW2 (module doc):
/// [`Error::Io`] when an input cannot be opened or read or an output cannot be written.
/// The errors of the writers of the RINEX text.
pub fn write_rinex(
    inputs: &[&dyn ConvertInput],
    scan: &ScanResult,
    outputs: &mut RinexOutputs<'_>,
) -> Result<WriteCounts, Error> {
    for (position, (kind, _)) in outputs.navigation.iter().enumerate() {
        if outputs.navigation[..position]
            .iter()
            .any(|(other, _)| other == kind)
        {
            return Err(Error::NavFileKind {
                reason: "two navigation outputs of one kind",
            });
        }
    }
    let options = &scan.options;
    let format = scan.format;
    let mut targets: Vec<NavTarget<'_>> = outputs
        .navigation
        .iter_mut()
        .map(|(kind, sink)| NavTarget {
            kind: *kind,
            header: scan.nav_header(*kind),
            sink: &mut **sink,
            count: 0,
        })
        .collect();
    let mut observation: Option<&mut dyn io::Write> = outputs
        .observation
        .as_mut()
        .map(|sink| &mut **sink as &mut dyn io::Write);
    let mut sbas_log: Option<&mut dyn io::Write> = outputs
        .sbas_log
        .as_mut()
        .map(|sink| &mut **sink as &mut dyn io::Write);
    write_headers(scan, observation.as_deref_mut(), &mut targets)?;

    let mut state = ObsState::default();
    // The flag of pass 1 stays (src/rcvraw.c:1351-1356, src/convrnx.c:1371-1372).
    state.marks.flag = scan.time_mark_pending;
    let mut sbas = SbasState::default();
    let mut stream = InputStream::new(format, options)?;
    stream.set_time(scan.first_time()); // src/convrnx.c:1357
    for (index, input) in inputs.iter().enumerate() {
        let Some(offset) = scan.replay_offset(index) else {
            continue; // src/convrnx.c:1399
        };
        stream.open(*input, index, offset)?;
        while let Some(events) = stream.next()? {
            // C reads `str->time` after the message (`src/convrnx.c:1408`, `1124`).
            let current = stream.time();
            if reached_end(current, options.end, options.tolerance) {
                stream.stop()?; // src/convrnx.c:1408
                break;
            }
            for event in events {
                match event {
                    RawEvent::Epoch(epoch) => {
                        if let Some(sink) = observation.as_deref_mut() {
                            convert_epoch(
                                options,
                                format,
                                &scan.obs_header,
                                &mut state,
                                sink,
                                EpochMetadata {
                                    half_cycles: scan.half_cycles.as_ref(),
                                    station: stream
                                        .station_id()
                                        .zip(current)
                                        .map(|(id, time)| (id, time, &scan.stations)),
                                },
                                epoch,
                            )?;
                        }
                    }
                    RawEvent::Navigation(NavEvent::SbasMessage(message)) => {
                        convert_sbas(
                            options,
                            &mut targets,
                            sbas_log.as_deref_mut(),
                            &mut sbas,
                            &message,
                        )?;
                    }
                    RawEvent::Navigation(event) => {
                        convert_navigation(options, &mut targets, current, &event)?;
                    }
                    RawEvent::Station(_) => {}
                    RawEvent::TimeMark(mark) => {
                        // C `decode_timtm2`, `src/rcv/ublox.c:1346-1357`; also with no
                        // observation output, as `convobs` returns at
                        // `src/convrnx.c:1046` and keeps it.
                        if mark.falling_edge.is_some() {
                            state.marks.flag = true;
                            state.marks.mark = Some(mark);
                        } else {
                            state.marks.flag = false;
                        }
                    }
                }
            }
        }
        stream.close();
    }
    if let Some(sink) = observation {
        sink.flush()?;
    }
    if let Some(sink) = sbas_log {
        sink.flush()?;
    }
    for target in &mut targets {
        target.sink.flush()?;
    }
    Ok(WriteCounts {
        observation: state.count,
        navigation: targets.iter().map(|target| target.count).collect(),
        sbas_log: sbas.log_count,
        time_marks: state.marks.count,
    })
}

/// The kind of navigation file that takes the records of a system, for a RINEX version.
/// C: the branches of `convnav`, `src/convrnx.c:1126-1191`, with `sep_nav` true for
/// version 2 (`src/convrnx.c:1104`) and false for version 3 (`convbin` never sets
/// `sep_nav`): one file for every system, or one file for each system. `convsbs` picks the
/// file of an SBAS record the same way (`src/convrnx.c:1198`, `1232-1239`).
pub(super) fn navigation_kind(version: u16, system: System) -> Option<NavFileKind> {
    if version > VERSION_2_LAST {
        return Some(NavFileKind::Mixed);
    }
    Some(match system {
        System::Gps => NavFileKind::Mixed,
        System::Glonass => NavFileKind::Glonass,
        System::Galileo => NavFileKind::Galileo,
        System::Qzss => NavFileKind::Qzss,
        System::BeiDou => NavFileKind::BeiDou,
        System::Navic => NavFileKind::NavIc,
        System::Sbas => NavFileKind::Sbas,
        _ => return None,
    })
}

/// An open navigation output of pass 2: its kind, its header and the count of records.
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
/// an ephemeris write nothing (C `convrnx_s` dispatches no type 9,
/// `src/convrnx.c:1411-1416`). A system that is not in the options, an excluded
/// satellite and a record that the time window refuses write nothing
/// (`src/convrnx.c:1111-1124`). The window starts at the start time minus the largest
/// `toe` difference of the system (`src/convrnx.c:1113-1124`) and has no interval. A
/// record that the writer leaves out still counts (`src/convrnx.c:1128-1129` and the
/// same lines of each branch); an output of the kind that is not open writes and counts
/// nothing.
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
    // Generic RTCM SBAS Kepler record has no SBAS store: KD-CW5 in this module doc.
    if system == System::Sbas {
        return Ok(());
    }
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
pub(crate) mod tests {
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
            source_slot: None,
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
        // next epoch: phase on slot 0 gets the bit; the flag of slot 0 does not mark slot 1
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
        // the flag of slot 1 waits and does not mark slot 0, which has a phase
        let mut no_phase = epoch(vec![one(
            g05,
            vec![signal(Code::L1C, Some(1.0), 0), signal(Code::L2L, None, 0)],
        )]);
        restore_slips(&mut slips, format, &mut no_phase);
        let lli: Vec<u8> = no_phase.satellites[0]
            .signals
            .iter()
            .map(|s| s.lli)
            .collect();
        assert_eq!(lli, [0, 0]);
        let mut with_phase = epoch(vec![one(g05, vec![signal(Code::L2L, Some(1.0), 0)])]);
        restore_slips(&mut slips, format, &mut with_phase);
        assert_eq!(with_phase.satellites[0].signals[0].lli, LLI_SLIP);
    }

    #[test]
    fn rtcm_slips_follow_source_slots_with_equal_codes() {
        // C save_slips/rest_slips key by slot, not code (src/convrnx.c:1005-1017).
        let satellite = sat(System::Gps, 5);
        let at_slot = |slot, lli| {
            let mut value = signal(Code::L1C, Some(1.0), lli);
            value.source_slot = Some(slot);
            value
        };
        let mut slips = Slips::default();
        save_slips(
            &mut slips,
            InputFormat::Rtcm3,
            &epoch(vec![one(satellite, vec![at_slot(4, LLI_SLIP)])]),
        );
        // Unslipped slot first: a code-derived slot would consume the flag there.
        let mut next = epoch(vec![one(satellite, vec![at_slot(0, 0), at_slot(4, 0)])]);
        restore_slips(&mut slips, InputFormat::Rtcm3, &mut next);
        assert_eq!(
            next.satellites[0]
                .signals
                .iter()
                .map(|s| (s.source_slot, s.lli))
                .collect::<Vec<_>>(),
            [(Some(0), 0), (Some(4), LLI_SLIP)]
        );
        assert!(slips.0.is_empty());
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
        let gps = sat(System::Gps, 1);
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

    pub(crate) fn options(version: u16) -> ConvertOptions {
        ConvertOptions {
            version,
            ..ConvertOptions::default()
        }
    }

    /// One navigation output for each kind over the buffers (one buffer for each kind).
    /// The headers take the version and the systems of the options.
    pub(crate) fn targets<'a>(
        options: &ConvertOptions,
        kinds: &[NavFileKind],
        buffers: &'a mut [Vec<u8>],
    ) -> Vec<NavTarget<'a>> {
        kinds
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
            .collect()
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
        let mut targets = targets(options, kinds, &mut buffers);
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
    fn an_sbas_kepler_record_writes_nothing() {
        // Defined safe drop, source-read C undefined path: KD-CW5 in this module doc.
        let event = NavEvent::Ephemeris(kepler_record(System::Sbas, 120));
        let cases = [
            (211, vec![NavFileKind::Mixed, NavFileKind::Sbas]),
            (304, vec![NavFileKind::Mixed]),
        ];
        for (version, kinds) in cases {
            for row in run(&options(version), &kinds, Some(now()), &event) {
                assert_eq!((row.1, row.2), (0, 0), "{version} {:?}", row.0);
            }
        }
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

    #[test]
    fn two_outputs_of_one_kind_are_refused() {
        let scan = crate::convert::scan::scan(&[], InputFormat::Ubx, &options(304)).unwrap();
        let (mut first, mut second) = (Vec::new(), Vec::new());
        let mut outputs = RinexOutputs::new();
        outputs.navigation.push((NavFileKind::Mixed, &mut first));
        outputs.navigation.push((NavFileKind::Mixed, &mut second));
        let result = write_rinex(&[], &scan, &mut outputs);
        assert!(matches!(result, Err(Error::NavFileKind { .. })));
        drop(outputs);
        assert!(first.is_empty() && second.is_empty());
    }

    #[test]
    fn a_slip_of_a_dropped_epoch_goes_to_the_next_written_one() {
        // `convobs` (`src/convrnx.c:1051-1060`): the slip is saved before the screen and
        // restored after it, and a hand-over duplicate returns before the save. Interval
        // 2 s keeps the epochs at 100 s and 102 s, tolerance 0.005 s.
        let mut options = options(304);
        options.interval = Some(2.0);
        let mut types = crate::rinex::ObsTypes::new();
        types.set(
            System::Gps,
            vec!["C1C".parse().unwrap(), "L1C".parse().unwrap()],
        );
        let time = |seconds| Time::from_gps_week(1481, seconds).unwrap();
        let mut header = ObsHeader::new(304, types, time(100.0), time(102.0));
        header.systems = vec![System::Gps];
        let (g05, g06) = (sat(System::Gps, 5), sat(System::Gps, 6));
        let at = |seconds, satellite, lli| ObsEpoch {
            time: time(seconds),
            satellites: vec![one(
                satellite,
                vec![signal(Code::L1C, Some(123_456.789), lli)],
            )],
            code_selection: None,
        };
        let mut state = ObsState::default();
        let mut text = Vec::new();
        let steps = [
            (100.0, g05, 0),
            (101.0, g05, LLI_SLIP), // dropped by the interval: the slip waits
            (99.0, g06, LLI_SLIP),  // earlier than the last epoch: a hand-over duplicate
            (102.0, g05, 0),
        ];
        let counts = [1, 1, 1, 2];
        for ((seconds, satellite, lli), count) in steps.into_iter().zip(counts) {
            let epoch = at(seconds, satellite, lli);
            convert_epoch(
                &options,
                InputFormat::Ubx,
                &header,
                &mut state,
                &mut text,
                EpochMetadata::default(),
                epoch,
            )
            .unwrap();
            assert_eq!(state.count, count, "{seconds}");
        }
        let text = String::from_utf8(text).unwrap();
        // `%14.3f` then the LLI digit: the epoch of 100 s has none, the one of 102 s has 1
        assert_eq!(text.matches("123456.789 ").count(), 1);
        assert_eq!(text.matches("123456.7891").count(), 1);
        assert!(state.slips.0.is_empty());
    }
}
