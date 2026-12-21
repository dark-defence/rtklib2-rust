// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Pass 1 of the converter: one scan of the inputs that gives the values of the RINEX
//! headers.
//!
//! C: `scan_file` (`src/convrnx.c:756-869`) with the parts of `convrnx` and `convrnx_s`
//! that run before and after it (`src/convrnx.c:1287-1441`, `1465-1500`), `setopt_file`
//! (`src/convrnx.c:355-365`) and `setopt_apppos` (`src/convrnx.c:1243-1258`). C scans the
//! inputs, then converts them in a second pass that also writes the header again at the
//! end. The scan here gives the header values of that second pass: the observation
//! types, the first and the last time of the epochs that pass 2 writes, the interval, the
//! GLONASS slots, the comments, the ionosphere and the approximate position.
//!
//! UBX returns one frame per call, with stream-time differences in KD-CI1 of
//! `convert/input.rs`. RTCM returns at a positive/error result, EOF or net 4096
//! bytes, with KD-RC1 recovery limit of [`crate::rtcm3::Rtcm3Reader`]. Only positive
//! RTCM results copy decoder time and active station ID. Both formats skip before
//! start and stop at end with configured tolerance. RTCM final metadata replay
//! continues after first position success; its decoder starts fresh.

use std::collections::{BTreeMap, BTreeSet};

use rtklib2_core::atmos::Klobuchar;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris, Navigation};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::spp::{Spp, SppOptions};
use rtklib2_core::time::Time;

use super::halfc::HalfCycles;
use super::input::InputStream;
use super::obstypes::{ObsKinds, select_obs_types};
use super::options::{ConvertInput, ConvertOptions, InputFormat, add_comment};
use super::sbas::{SbasState, convert_sbas};
use super::screen::{before_start, is_handover_duplicate, reached_end, screen_time};
use super::stations::StationList;
use super::write::sort_satellites;
use crate::Error;
use crate::navmsg::NavEvent;
use crate::raw::RawEvent;
use crate::rinex::write_obs::RNX_SYSTEMS;
use crate::rinex::{NavFileKind, NavHeader, NavIonosphere, ObsHeader};
use crate::rtcm3::StationInfo;

/// Systems of C `sys_GRS` that every RINEX version of the converter has: GPS, GLONASS and
/// SBAS (`src/convrnx.c:1470`).
const SYSTEMS_GRS: [System; 3] = [System::Gps, System::Glonass, System::Sbas];

/// The rows of the `if` chain of C that limits the systems by the version
/// (`src/convrnx.c:1479-1484`): the last version of the row and the systems that the row
/// adds to [`SYSTEMS_GRS`]. The first row with a last version at or above the version
/// holds. A version above the last row keeps every system.
const SYSTEMS_BY_VERSION: [(u16, &[System]); 6] = [
    (210, &[]),
    (211, &[System::Galileo]),
    (212, &[System::Galileo, System::BeiDou]),
    (300, &[System::Galileo]),
    (301, &[System::Galileo, System::BeiDou]),
    (302, &[System::Galileo, System::BeiDou, System::Qzss]),
];

/// Last version that has only two frequencies (`opt->rnxver<=210`,
/// `src/convrnx.c:1487`).
const VERSION_TWO_FREQUENCIES: u16 = 210;

/// Number of frequencies of that version (`freqtype&=0x3`, `src/convrnx.c:1487`).
const FREQUENCIES_TWO: u8 = 2;

/// The systems that the converter keeps for a RINEX version: the given systems that the
/// version allows. C: `convrnx`, `src/convrnx.c:1479-1484`.
fn systems_for_version(version: u16, systems: &[System]) -> Vec<System> {
    let allowed: Option<Vec<System>> = SYSTEMS_BY_VERSION
        .iter()
        .find(|(last, _)| version <= *last)
        .map(|(_, added)| SYSTEMS_GRS.iter().chain(added.iter()).copied().collect());
    systems
        .iter()
        .copied()
        .filter(|system| allowed.as_ref().is_none_or(|list| list.contains(system)))
        .collect()
}

/// The number of frequencies that the converter keeps for a RINEX version. C: `convrnx`,
/// `src/convrnx.c:1487`.
fn frequencies_for_version(version: u16, frequencies: u8) -> u8 {
    if version <= VERSION_TWO_FREQUENCIES {
        frequencies.min(FREQUENCIES_TWO)
    } else {
        frequencies
    }
}

/// Most codes of one system that the scan keeps (`n[l]<32`, `src/convrnx.c:795`).
const MAX_CODES_PER_SYSTEM: usize = 32;

/// Number of GLONASS slots (`MAXPRNGLO`, `src/rtklib.h:174`).
const GLONASS_SLOTS: usize = 27;

/// Offset of a GLONASS channel in the table of C, where 0 means no channel
/// (`glo_fcn[prn-1]=geph.frq+8`, `src/convrnx.c:860`).
const GLONASS_CHANNEL_OFFSET: i32 = 8;

/// The Klobuchar values of the systems that have them, as the last navigation messages
/// gave them.
#[derive(Default)]
struct Klobuchars {
    gps: Option<Klobuchar>,
    qzss: Option<Klobuchar>,
    beidou: Option<Klobuchar>,
}

/// What pass 1 collects from the inputs.
struct Collected {
    /// The codes seen for each system with the kinds seen, in the order of first sight
    /// (`codes` and `types` of `scan_file`).
    seen: Vec<(System, Code, ObsKinds)>,
    /// Every code seen in the systems of the options, also one that the limit of 32 left
    /// out of `seen`.
    codes: BTreeSet<(System, Code)>,
    /// For each input: whether a message passed the time tests (`mask`,
    /// `src/convrnx.c:777`).
    with_data: Vec<bool>,
    /// Required source suffixes for both replays, separate from header metadata.
    replay_offsets: Vec<Option<u64>>,
    /// The input and the time of each epoch that has satellites and comes before the stop
    /// of the pass. Pass 2 sees these epochs.
    epochs: Vec<(usize, Time)>,
    /// The GLONASS channels plus 8, 0 for none (C `glo_fcn`).
    glonass_table: [i32; GLONASS_SLOTS],
    /// The channel of the last GLONASS ephemeris of each slot.
    ephemeris_channels: [Option<i32>; GLONASS_SLOTS],
    klobuchars: Klobuchars,
    /// The Galileo ionosphere values `ai0`, `ai1`, `ai2`.
    galileo: Option<[f64; 3]>,
    /// The first time of the stream (C `str->tstart`), where pass 2 starts.
    first_time: Option<Time>,
    /// C `obs.flag` 5 at the end of pass 1: the last time mark message had a new falling
    /// edge.
    time_mark_pending: bool,
    /// The half-cycle spans, with the option `half_cycle` (C `str->halfc`).
    half_cycles: Option<HalfCycles>,
    stations: StationList,
    final_station: StationInfo,
}

impl Collected {
    /// Takes the effect of a navigation message: the channel of a GLONASS ephemeris and the
    /// Klobuchar values. C: the decoder fills `raw->nav`, which `scan_file` reads at its
    /// end (`src/convrnx.c:858-860`) and the header writer reads later.
    fn take_navigation(&mut self, event: &NavEvent) {
        match event {
            NavEvent::GlonassEphemeris(ephemeris) => {
                let slot = usize::from(ephemeris.satellite.prn()).checked_sub(1);
                if let Some(place) = slot.and_then(|slot| self.ephemeris_channels.get_mut(slot)) {
                    *place = Some(ephemeris.channel);
                }
            }
            NavEvent::Klobuchar(klobuchar) => self.klobuchars.gps = Some(*klobuchar),
            NavEvent::QzssKlobuchar(klobuchar) => self.klobuchars.qzss = Some(*klobuchar),
            NavEvent::BeiDouKlobuchar(klobuchar) => self.klobuchars.beidou = Some(*klobuchar),
            _ => {}
        }
    }

    /// Takes the codes and the kinds of one epoch. C: the loops of `scan_file`
    /// (`src/convrnx.c:779-802`): a satellite of a system that is not in the options is
    /// skipped; a code is new when the system has fewer than 32 codes; a kind is set by a
    /// value that is not 0. With the option `half_cycle` the signals of each satellite also
    /// update the half-cycle spans after the code loop (`src/convrnx.c:805-808`).
    fn take_epoch(&mut self, epoch: &ObsEpoch, systems: &[System], format: InputFormat) {
        for satellite in &epoch.satellites {
            let system = satellite.satellite.system();
            if !systems.contains(&system) || !RNX_SYSTEMS.contains(&system) {
                continue;
            }
            for signal in &satellite.signals {
                self.codes.insert((system, signal.code));
                let known = self
                    .seen
                    .iter()
                    .position(|(seen, code, _)| *seen == system && *code == signal.code);
                let count = self
                    .seen
                    .iter()
                    .filter(|(seen, ..)| *seen == system)
                    .count();
                let place = match known {
                    Some(place) => place,
                    None if count < MAX_CODES_PER_SYSTEM => {
                        self.seen.push((system, signal.code, ObsKinds::default()));
                        self.seen.len() - 1
                    }
                    None => continue,
                };
                let kinds = &mut self.seen[place].2;
                kinds.code |= signal.pseudorange.is_some();
                kinds.phase |= signal.phase.is_some();
                kinds.doppler |= signal.doppler.is_some();
                kinds.strength |= signal.snr.is_some();
            }
            if let Some(half_cycles) = &mut self.half_cycles {
                half_cycles.update(format, epoch.time, satellite); // src/convrnx.c:805-808
            }
        }
    }
}

/// Pass 1: reads the inputs in order and collects what the headers and pass 2 need. C:
/// `scan_file`, `src/convrnx.c:756-869`, with the start of `convrnx_s` before it
/// (`src/convrnx.c:1322-1331`).
///
/// A message is skipped while the time of the input is before the start time, and the
/// scan of an input stops when the time reaches the end time (`src/convrnx.c:775-776`);
/// the messages of the stop and of the skip are still decoded, so their navigation data
/// count. C goes on with the next input after a stop.
///
/// The code of the GLONASS channels follows the order of C: the channels of the options
/// first, then the channel of the receiver messages for a slot with none, then the
/// channel of the last GLONASS ephemeris of the slot (`src/convrnx.c:1328-1330`,
/// `src/rcv/ublox.c:472-474`, `src/convrnx.c:858-860`).
fn collect(
    inputs: &[&dyn ConvertInput],
    format: InputFormat,
    options: &ConvertOptions,
) -> Result<Collected, Error> {
    let mut stream = InputStream::new(format, options)?;
    match format {
        InputFormat::Ubx => stream.set_time(options.start.map(|start| start - 1.0)),
        InputFormat::Rtcm3 => stream.set_time(Some(
            options
                .rtcm_time
                .or(options.start)
                .or(options.end)
                .ok_or(Error::Rtcm3 {
                    number: 0,
                    reason: "no time for RTCM 3 data: give -tr",
                })?,
        )),
    }
    stream.seed_glonass_channels(&options.glonass_channels);
    let mut collected = Collected {
        seen: Vec::new(),
        codes: BTreeSet::new(),
        with_data: vec![false; inputs.len()],
        replay_offsets: vec![None; inputs.len()],
        epochs: Vec::new(),
        glonass_table: [0; GLONASS_SLOTS],
        ephemeris_channels: [None; GLONASS_SLOTS],
        klobuchars: Klobuchars::default(),
        galileo: None,
        first_time: None,
        time_mark_pending: false,
        half_cycles: options.half_cycle.then(HalfCycles::default),
        stations: StationList::default(),
        final_station: StationInfo::default(),
    };
    for &(slot_number, channel) in &options.glonass_channels {
        let slot = usize::from(slot_number).checked_sub(1);
        if let Some(place) = slot.and_then(|slot| collected.glonass_table.get_mut(slot)) {
            *place = channel.saturating_add(GLONASS_CHANNEL_OFFSET);
        }
    }
    for (index, input) in inputs.iter().enumerate() {
        stream.open(*input, index, 0)?;
        while let Some(events) = stream.next()? {
            let time = stream.time();
            for event in &events {
                match event {
                    RawEvent::Navigation(navigation) => collected.take_navigation(navigation),
                    // C decodes the message before the tests of the start and end time
                    // (src/convrnx.c:774-776); pass 1 never clears the flag.
                    RawEvent::TimeMark(mark) => {
                        collected.time_mark_pending = mark.falling_edge.is_some();
                    }
                    RawEvent::Epoch(_) | RawEvent::Station(_) => {}
                }
            }
            let stop = reached_end(time, options.end, options.tolerance);
            for event in &events {
                if let RawEvent::Epoch(epoch) = event
                    && !stop
                    && !epoch.satellites.is_empty()
                {
                    collected.epochs.push((index, epoch.time));
                }
            }
            if before_start(time, options.start, options.tolerance) {
                continue;
            }
            if stop {
                stream.stop()?;
                break;
            }
            collected.with_data[index] = true;
            collected.replay_offsets[index] = Some(0);
            if let Some((origin, offset)) = stream.frame_origin() {
                for (i, start) in collected
                    .replay_offsets
                    .iter_mut()
                    .enumerate()
                    .take(index)
                    .skip(origin)
                {
                    let needed = if i == origin { offset } else { 0 };
                    *start = Some(start.map_or(needed, |old| old.min(needed)));
                }
            }
            for event in &events {
                if let RawEvent::Epoch(epoch) = event {
                    collected.take_epoch(epoch, &options.systems, format);
                }
                if let (Some(id), Some(time)) = (stream.station_id(), time) {
                    match event {
                        RawEvent::Epoch(_) => collected.stations.update(id, time),
                        RawEvent::Station(station) => collected.stations.update_info(id, station),
                        _ => {}
                    }
                }
            }
        }
        stream.close();
    }
    collected.finish_glonass(&stream);
    collected.galileo = stream.galileo_ionosphere();
    collected.first_time = stream.first_time();
    collected.final_station = stream.station().cloned().unwrap_or_default();
    Ok(collected)
}

impl Collected {
    /// Fills the GLONASS table at the end of the scan: the channel of the receiver
    /// messages where the table has none, then the channel of the last ephemeris of each
    /// slot, which wins over both.
    fn finish_glonass(&mut self, stream: &InputStream<'_>) {
        for (index, place) in self.glonass_table.iter_mut().enumerate() {
            let satellite = u8::try_from(index + 1)
                .ok()
                .and_then(|prn| Satellite::new(System::Glonass, prn).ok());
            let channel = satellite.and_then(|satellite| stream.glonass_channel(satellite));
            if let (0, Some(channel)) = (*place, channel) {
                *place = channel + GLONASS_CHANNEL_OFFSET;
            }
            if let Some(channel) = self.ephemeris_channels[index] {
                *place = channel.saturating_add(GLONASS_CHANNEL_OFFSET);
            }
        }
    }
}

/// The text of the format in the header comment `format: ...` (`formatstrs[format]`,
/// `src/rtkcmn.c:239` for UBX).
fn format_text(format: InputFormat) -> &'static str {
    match format {
        InputFormat::Ubx => "u-blox UBX",
        InputFormat::Rtcm3 => "RTCM 3",
    }
}

/// The comments of the headers: the comments of the options, then `format: ...`, then
/// `options: ...` when there are receiver options, then `log: ...` for each input that
/// had data. C: `setopt_file`, `src/convrnx.c:355-365`.
fn header_comments(
    inputs: &[&dyn ConvertInput],
    format: InputFormat,
    options: &ConvertOptions,
    with_data: &[bool],
) -> Vec<String> {
    let mut comments = options.header.comments.clone();
    add_comment(&mut comments, &format!("format: {}", format_text(format)));
    if !options.receiver_options.is_empty() {
        add_comment(
            &mut comments,
            &format!("options: {}", options.receiver_options),
        );
    }
    for (input, _) in inputs
        .iter()
        .zip(with_data)
        .filter(|(_, with_data)| **with_data)
    {
        add_comment(&mut comments, &format!("log: {}", input.name()));
    }
    comments
}

/// The GLONASS slots and their channels for the header line `GLONASS SLOT / FRQ #`: each
/// slot with a channel, in the order of the slot number, when GLONASS is in the systems.
/// C: `outrnx_glo_fcn`, `src/rinex.c:2188-2201`.
fn glonass_slots(table: &[i32; GLONASS_SLOTS], systems: &[System]) -> Vec<(u8, i32)> {
    if !systems.contains(&System::Glonass) {
        return Vec::new();
    }
    (1..=u8::MAX)
        .zip(table)
        .filter(|(_, entry)| **entry != 0)
        .map(|(slot, entry)| (slot, entry - GLONASS_CHANNEL_OFFSET))
        .collect()
}

/// The time zero of C, for a header with no epoch (`gtime_t` with `time` 0).
#[allow(clippy::expect_used, reason = "the fraction 0.0 is always valid")]
fn time_zero() -> Time {
    Time::from_parts(0, 0.0).expect("a fraction of 0 is valid")
}

/// The first and the last time of the epochs that pass 2 writes: each epoch of an input
/// that had data, in order, goes through the hand-over guard and then the screen. C:
/// `convobs`, `src/convrnx.c:1050-1052`, `1057` and `1094-1095`.
fn written_times(collected: &Collected, options: &ConvertOptions) -> (Time, Time) {
    let (mut first, mut last, mut guard) = (None, None, None);
    for &(index, time) in &collected.epochs {
        if !collected.with_data[index] || is_handover_duplicate(time, guard, options.tolerance) {
            continue;
        }
        guard = Some(time);
        if screen_time(
            time,
            options.start,
            options.end,
            options.interval,
            options.tolerance,
        ) {
            first = first.or(Some(time));
            last = Some(time);
        }
    }
    (
        first.unwrap_or_else(time_zero),
        last.unwrap_or_else(time_zero),
    )
}

/// The navigation header that the options and the scan give, for the file kind
/// [`NavFileKind::Mixed`]. The ionosphere is there only when the options ask for it
/// (`-oi`); C writes the values that the decoder holds at the end of the scan.
fn navigation_header(
    collected: &Collected,
    options: &ConvertOptions,
    comments: &[String],
) -> NavHeader {
    let mut header = NavHeader::new(options.version, NavFileKind::Mixed);
    header.program = options.program.clone();
    header.run_by = options.run_by.clone();
    header.date = options.date.clone();
    header.comments = comments.to_vec();
    header.systems = options.systems.clone();
    if options.ionosphere {
        let klobuchars = &collected.klobuchars;
        header.ionosphere = NavIonosphere {
            gps: klobuchars.gps,
            galileo: collected.galileo,
            qzss: klobuchars.qzss,
            beidou: klobuchars.beidou,
            ..NavIonosphere::default()
        };
    }
    header
}

/// The navigation data of the replay, in the shape of the store of the C decoder: for
/// each satellite the last Kepler record and the last GLONASS record that the messages
/// gave (`raw->nav.eph[sat-1]`, `src/rcv/ublox.c:868`, `990`, `1104`;
/// `raw->nav.geph[prn-1]`, `src/rcv/ublox.c:1155`), and the GPS Klobuchar values of the
/// last message (`raw->nav.ion_gps`, `src/rcv/ublox.c:886`). A record that repeats the
/// held one gives no event (`src/rcv/ublox.c:861-866`), so the held one stays. The UBX
/// decoder gives no Galileo F/NAV record; RTCM keeps both sets, primary before F/NAV, in
/// decoder array order. The SBAS records are those of the decoder store too
/// (`raw->nav.seph`): the current and the previous record of each PRN, in the order of
/// the C array, from `convert_sbas` as in pass 2 (`src/convrnx.c:1230`).
#[derive(Default)]
struct ReplayStore {
    ephemerides: BTreeMap<(bool, Satellite), Ephemeris>,
    decoder_order: bool,
    glonass: BTreeMap<Satellite, GlonassEphemeris>,
    klobuchar: Option<Klobuchar>,
    sbas: SbasState,
}

impl ReplayStore {
    /// Takes one navigation event; `true` when the store changed.
    fn take(&mut self, event: NavEvent) -> bool {
        match event {
            NavEvent::Ephemeris(record) => {
                if record.satellite.system() == System::Sbas {
                    return false;
                }
                // Primary array before F/NAV (src/rtcm3.c:1369,1374,1450,1455).
                let set = record.is_galileo_fnav();
                self.ephemerides.insert((set, record.satellite), record);
            }
            NavEvent::GlonassEphemeris(record) => {
                self.glonass.insert(record.satellite, record);
            }
            NavEvent::Klobuchar(values) => self.klobuchar = Some(values),
            _ => return false,
        }
        true
    }

    /// The store as the navigation data of the single point solution.
    fn navigation(&self) -> Navigation {
        let records = self.ephemerides.values().cloned().collect();
        let mut navigation = if self.decoder_order {
            let mut navigation = Navigation::new(Vec::new(), self.klobuchar);
            navigation.replace_ephemerides(records);
            navigation
        } else {
            Navigation::new(records, self.klobuchar)
        };
        for record in self.glonass.values() {
            navigation.insert_glonass(record.clone());
        }
        navigation.replace_sbas(self.sbas.records());
        navigation
    }
}

struct ReplayResult {
    position: EcefPosition,
    glonass_table: [i32; GLONASS_SLOTS],
}

/// Approximate position and final metadata from one replay. C: `setopt_apppos`,
/// `src/convrnx.c:1243-1258`, called by pass 2 after each observation message while the
/// position is 0 (`src/convrnx.c:1418-1420`).
///
/// The inputs are decoded again from the start, as pass 2 does, and the replay stops where
/// the scan stopped. The navigation data are a `ReplayStore`, the shape of the C decoder
/// store: they start with no record (C clears the ephemerides after the scan, and the new
/// decoder has none) and with the ionosphere of the end of the scan (`init_raw` does not
/// reset it, `src/rcvraw.c:1300-1380`). For each epoch a new single point solution runs
/// with default options and converter systems, from position 0, on retained decoder
/// slots. First success gives position. UBX returns then; RTCM continues decoding
/// for final header channels, with a fresh table and no scan-only user seed.
/// Nonzero station position suppresses solving, while metadata replay still runs.
/// With [`ConvertOptions::sort_satellites`] an epoch that passes the hand-over guard and
/// the screen of pass 2 is sorted first (C sorts in `convobs` before `setopt_apppos`,
/// `src/convrnx.c:1083-1085`, `1418-1420`). An SBAS message goes through `convert_sbas`
/// as in pass 2 (`src/convrnx.c:1230`), so an SBAS satellite is used once a message of
/// type 9 gave its record and SBAS is one of the systems (`prcopt.navsys=opt->navsys`,
/// `src/convrnx.c:1249`).
fn approx_position(
    inputs: &[&dyn ConvertInput],
    format: InputFormat,
    options: &ConvertOptions,
    collected: &Collected,
) -> Result<ReplayResult, Error> {
    let mut stream = InputStream::new(format, options)?;
    stream.set_time(collected.first_time); // src/convrnx.c:1357
    let mut store = ReplayStore {
        klobuchar: collected.klobuchars.gps,
        decoder_order: format == InputFormat::Rtcm3,
        ..ReplayStore::default()
    };
    let mut navigation = store.navigation();
    let mut changed = false;
    let mut position = options
        .header
        .approx_position
        .unwrap_or(EcefPosition::from_raw([0.0; 3]));
    let mut positioned = position
        .as_array()
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        > 0.0;
    let mut guard = None;
    let mut spp_options = SppOptions::default();
    spp_options.systems = options.systems.clone();
    for (index, input) in inputs.iter().enumerate() {
        let Some(offset) = replay_offset(&collected.with_data, &collected.replay_offsets, index)
        else {
            continue;
        };
        stream.open(*input, index, offset)?;
        while let Some(events) = stream.next()? {
            if reached_end(stream.time(), options.end, options.tolerance) {
                stream.stop()?;
                break;
            }
            for event in events {
                match event {
                    RawEvent::Navigation(NavEvent::SbasMessage(message)) => {
                        // C `convsbs` (`src/convrnx.c:1230`) with no output and no log.
                        changed |= convert_sbas(options, &mut [], None, &mut store.sbas, &message)?;
                    }
                    RawEvent::Navigation(event) => changed |= store.take(event),
                    RawEvent::TimeMark(_) | RawEvent::Station(_) => {}
                    RawEvent::Epoch(mut epoch) => {
                        if positioned {
                            continue;
                        }
                        if options.sort_satellites
                            && !epoch.satellites.is_empty()
                            && !is_handover_duplicate(epoch.time, guard, options.tolerance)
                        {
                            guard = Some(epoch.time);
                            if screen_time(
                                epoch.time,
                                options.start,
                                options.end,
                                options.interval,
                                options.tolerance,
                            ) {
                                sort_satellites(&mut epoch); // src/convrnx.c:1083-1085
                            }
                        }
                        if changed {
                            navigation = store.navigation();
                            changed = false;
                        }
                        // A new engine for each epoch: C starts `pntpos` from `sol.rr`=0.
                        let mut spp = Spp::new(spp_options.clone());
                        if let Ok(solution) = spp.solve(&epoch, &navigation) {
                            position = solution.position;
                            positioned = true;
                            if format == InputFormat::Ubx {
                                return Ok(ReplayResult {
                                    position,
                                    glonass_table: collected.glonass_table,
                                });
                            }
                        }
                    }
                }
            }
        }
        stream.close();
    }
    let mut glonass_table = collected.glonass_table;
    if format == InputFormat::Rtcm3 {
        glonass_table = [0; GLONASS_SLOTS];
        for (index, entry) in glonass_table.iter_mut().enumerate() {
            if let Ok(satellite) = Satellite::new(System::Glonass, (index + 1) as u8)
                && let Some(channel) = stream.final_glonass_channel(satellite)
            {
                *entry = channel + GLONASS_CHANNEL_OFFSET;
            }
        }
    }
    Ok(ReplayResult {
        position,
        glonass_table,
    })
}

/// The header values that pass 1 gives.
///
/// [`ScanResult::obs_header`] is the header of the observation file, complete: it can go
/// to [`write_obs_header`](crate::rinex::write_obs_header). The navigation headers come
/// from [`ScanResult::nav_header`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ScanResult {
    /// The header of the observation file.
    pub obs_header: ObsHeader,
    /// The navigation header, for the mixed file.
    navigation: NavHeader,
    /// The codes seen and their kinds, see [`ScanResult::seen_codes`].
    seen: Vec<(System, Code, ObsKinds)>,
    /// The options of the scan, limited by the version: pass 2 uses the same.
    pub(super) options: ConvertOptions,
    /// The format of the inputs.
    pub(super) format: InputFormat,
    /// The first time of the stream (C `str->tstart`), where pass 2 starts.
    first_time: Option<Time>,
    /// For each input: whether pass 1 found data in it (C `mask`).
    pub(super) with_data: Vec<bool>,
    replay_offsets: Vec<Option<u64>>,
    /// C `obs.flag` 5 at the end of pass 1: the last UBX-TIM-TM2 message had a new falling
    /// edge. Pass 2 starts with it, as `init_raw` does not reset the flag
    /// (`src/rcvraw.c:1351-1356`, `src/convrnx.c:1371-1372`).
    pub(super) time_mark_pending: bool,
    /// The half-cycle spans of pass 1; `None` without the option `half_cycle`.
    pub(super) half_cycles: Option<HalfCycles>,
    pub(super) stations: StationList,
}

impl ScanResult {
    /// Required replay suffix; complete-frame inputs keep original whole-file policy.
    pub(super) fn replay_offset(&self, index: usize) -> Option<u64> {
        replay_offset(&self.with_data, &self.replay_offsets, index)
    }

    /// The codes that the data have for each system of the options, with the kinds seen
    /// for each code, in the order of first sight (C `codes` and `types` of `scan_file`,
    /// `src/convrnx.c:756-802`): the epochs in order, the satellites in the order of the
    /// epoch, the signals of a satellite in the order of their slot, one signal for each
    /// slot as the C decoder keeps them (`src/rcv/ublox.c:534-541`). At most 32 codes for
    /// each system. The observation types of the header come from these values by
    /// [`select_obs_types`].
    pub fn seen_codes(&self) -> &[(System, Code, ObsKinds)] {
        &self.seen
    }

    /// The first time of the stream (C `str->tstart`). C takes it for the keywords of the
    /// output paths when the options have no start time (`src/convrnx.c:1343`).
    /// UBX start time is seeded less 1 s when first message gives no time
    /// (`src/convrnx.c:1325`, `298-300`). RTCM starts at `rtcm_time`, then `start`,
    /// then `end`, without subtracting 1 s; first C-call boundary captures stream
    /// time, including budget/EOF. No library file metadata or clock lookup.
    pub fn first_time(&self) -> Option<Time> {
        self.first_time
    }

    /// The header of a navigation file of the given kind: the values are those of the
    /// observation header (version, program, comments, systems, ionosphere).
    pub fn nav_header(&self, kind: NavFileKind) -> NavHeader {
        NavHeader {
            kind,
            ..self.navigation.clone()
        }
    }
}

/// Pass 1 of the converter: scans the inputs and gives the header values.
///
/// The options are limited first by the RINEX version: the systems that the version has
/// and, up to version 2.10, two frequencies (`convrnx`, `src/convrnx.c:1479-1487`); the
/// systems of the result are the limited ones. The steps follow, each as C does them:
///
/// * the scan of the inputs (`scan_file`): skip before the start time, stop at the end
///   time, the codes and the kinds seen for each system, with
///   [`ConvertOptions::half_cycle`] the half-cycle spans that pass 2 uses
///   (`src/convrnx.c:805-808`), and the observation types of [`select_obs_types`];
/// * the first and the last time of the epochs that pass 2 writes, and the interval of
///   the options;
/// * GLONASS slots: UBX uses last ephemeris, then option, then reported channel.
///   RTCM uses final fresh-pass decoder ephemeris, then its observation table;
///   scan-only user table is not restored after C `init_rtcm` reset;
/// * comments: options, RTCM station list when selected, `format: ...`, `options: ...` for
///   receiver options, and `log: ...` for each input that had data;
/// * the ionosphere (when the options ask for it): the values at the end of the scan;
/// * RTCM station fields with C grouped option gates; nonzero station position
///   overrides option position. Otherwise approximate position comes from the
///   first successful solve when no nonzero position was supplied;
/// * the approximate position, when needed: the
///   first single point solution of pass 2 of C (`setopt_apppos`,
///   `src/convrnx.c:1243-1258`, called at `1418-1420`), with the store of the C decoder
///   (one record for each satellite, the last one; for SBAS the current and the previous
///   record of each PRN) and the signal of slot 0 of each satellite (`src/pntpos.c:118`);
/// * the texts and numbers of [`ConvertOptions::header`].
///
/// # Errors
///
/// [`Error::ReceiverOption`] for a word of [`ConvertOptions::receiver_options`] that the
/// decoder does not take (KD-CS4 of [`InputFormat::check_receiver_options`]).
/// [`Error::Rtcm3`] with number 0 when RTCM has no reference, start or end time,
/// before any input is opened.
///
/// KD-CS1: [`Error::Io`] when an input cannot be opened or read. C skips an input that it
/// cannot open (`src/convrnx.c:771-773`), ends an input at a read error as at its end
/// (`input_ubxf` gives -2, `src/rcv/ublox.c:1475`, `1480`, `1488`; loop
/// `src/convrnx.c:774`) with the data read so far, and goes on with the next input. With
/// readable inputs, framing differs as KD-CI2 of [`crate::convert`] and KD-UF1 of
/// [`crate::ubx`] state. The errors of [`select_obs_types`].
pub fn scan(
    inputs: &[&dyn ConvertInput],
    format: InputFormat,
    options: &ConvertOptions,
) -> Result<ScanResult, Error> {
    format.check_receiver_options(&options.receiver_options)?;
    let mut limited = options.clone();
    if format == InputFormat::Ubx {
        limited.rtcm_time = None;
    }
    limited.systems = systems_for_version(options.version, &options.systems);
    limited.frequencies = frequencies_for_version(options.version, options.frequencies);
    let collected = collect(inputs, format, &limited)?;
    let types = select_obs_types(
        limited.version,
        &collected.seen,
        &limited.systems,
        limited.frequencies,
        &limited.mask,
        limited.kinds,
    )?;
    let (first, last) = written_times(&collected, &limited);
    if format == InputFormat::Rtcm3 {
        limited.header = collected.stations.initial_fields(
            &limited.header,
            limited.start,
            &collected.final_station,
        );
    }
    let comments = header_comments(inputs, format, &limited, &collected.with_data);
    let fields = &limited.header;
    let mut header = ObsHeader::new(limited.version, types, first, last);
    header.program = limited.program.clone();
    header.run_by = limited.run_by.clone();
    header.date = limited.date.clone();
    header.comments = comments.clone();
    header.marker_name = fields.marker_name.clone();
    header.marker_number = fields.marker_number.clone();
    header.marker_type = fields.marker_type.clone();
    header.observer = fields.observer.clone();
    header.agency = fields.agency.clone();
    header.receiver = fields.receiver.clone();
    header.antenna = [fields.antenna[0].clone(), fields.antenna[1].clone()];
    let replay = if format == InputFormat::Rtcm3 || fields.approx_position.is_none() {
        Some(approx_position(inputs, format, &limited, &collected)?)
    } else {
        None
    };
    header.approx_position = replay
        .as_ref()
        .map(|result| result.position)
        .or(fields.approx_position)
        .unwrap_or(EcefPosition::from_raw([0.0; 3]));
    header.antenna_delta = fields.antenna_delta;
    header.systems = limited.systems.clone();
    header.masked = collected
        .codes
        .iter()
        .filter(|(system, code)| !limited.mask.allows(*system, *code))
        .copied()
        .collect();
    header.interval = limited.interval.filter(|interval| *interval > 0.0);
    let glonass_table = replay
        .as_ref()
        .map_or(&collected.glonass_table, |result| &result.glonass_table);
    header.glonass_slots = glonass_slots(glonass_table, &limited.systems);
    header.excluded = limited.excluded.clone();
    Ok(ScanResult {
        obs_header: header,
        navigation: navigation_header(&collected, &limited, &comments),
        seen: collected.seen,
        options: limited,
        format,
        first_time: collected.first_time,
        with_data: collected.with_data,
        replay_offsets: collected.replay_offsets,
        time_mark_pending: collected.time_mark_pending,
        half_cycles: collected.half_cycles,
        stations: collected.stations,
    })
}

/// One selection rule for approximate-position replay and pass 2.
fn replay_offset(with_data: &[bool], offsets: &[Option<u64>], index: usize) -> Option<u64> {
    if with_data.get(index).copied().unwrap_or(false) {
        Some(0)
    } else {
        offsets.get(index).copied().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::time::CalendarFields;

    use crate::navmsg::glonass::GlonassNav;
    use crate::navmsg::gps_lnav::GpsLnav;
    use crate::navmsg::gps_lnav::tests::{now, sample_words};
    use crate::ubx::Frame;
    use crate::ubx::rawx::RawxMeasurement;
    use crate::ubx::rawx::tests::{meas, payload, rawx};

    /// The seven systems of `convbin` without `-y`.
    const ALL: [System; 7] = [
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::Qzss,
        System::Sbas,
        System::BeiDou,
        System::Navic,
    ];

    // Expected values are worked by hand from the `if` chain of `convrnx`
    // (`src/convrnx.c:1479-1487`).

    #[test]
    fn the_version_limits_the_systems() {
        use System::{BeiDou, Galileo, Glonass, Gps, Navic, Qzss, Sbas};
        let rows: [(u16, &[System]); 8] = [
            (200, &[Gps, Glonass, Sbas]),
            (210, &[Gps, Glonass, Sbas]),
            (211, &[Gps, Glonass, Galileo, Sbas]),
            (212, &[Gps, Glonass, Galileo, Sbas, BeiDou]),
            (300, &[Gps, Glonass, Galileo, Sbas]),
            (301, &[Gps, Glonass, Galileo, Sbas, BeiDou]),
            (302, &[Gps, Glonass, Galileo, Qzss, Sbas, BeiDou]),
            (303, &[Gps, Glonass, Galileo, Qzss, Sbas, BeiDou, Navic]),
        ];
        for (version, expected) in rows {
            assert_eq!(systems_for_version(version, &ALL), expected, "{version}");
        }
        // Only the given systems stay, in the given order.
        assert_eq!(
            systems_for_version(211, &[System::Galileo, System::Qzss, System::Gps]),
            [System::Galileo, System::Gps]
        );
        assert!(systems_for_version(304, &[]).is_empty());
    }

    #[test]
    fn up_to_version_2_10_two_frequencies_stay() {
        assert_eq!(frequencies_for_version(210, 6), 2);
        assert_eq!(frequencies_for_version(210, 7), 2);
        assert_eq!(frequencies_for_version(210, 1), 1);
        assert_eq!(frequencies_for_version(211, 6), 6);
        assert_eq!(frequencies_for_version(304, 3), 3);
    }

    #[test]
    fn glonass_slots_are_the_slots_with_a_channel_in_order() {
        // The table holds channel + 8; 0 is no channel. Slot 3 has channel -7, slot 10 has
        // channel 0 (stored as 8), slot 27 has channel 6.
        let mut table = [0; GLONASS_SLOTS];
        table[2] = 1;
        table[9] = 8;
        table[26] = 14;
        assert_eq!(
            glonass_slots(&table, &[System::Gps, System::Glonass]),
            [(3, -7), (10, 0), (27, 6)]
        );
        // Without GLONASS in the systems there is no slot (`opt->navsys&SYS_GLO`).
        assert!(glonass_slots(&table, &[System::Gps]).is_empty());
        assert!(glonass_slots(&[0; GLONASS_SLOTS], &ALL).is_empty());
    }

    /// An input that is a block of bytes.
    struct Bytes(Vec<u8>);

    impl ConvertInput for Bytes {
        fn name(&self) -> &str {
            "made-up"
        }

        fn open(&self) -> std::io::Result<Box<dyn std::io::Read + '_>> {
            Ok(Box::new(self.0.as_slice()))
        }
    }

    #[test]
    fn fragment_replay_keeps_metadata_mask_and_exact_suffix() {
        use super::super::input::tests::epoch_frame;
        use crate::ubx::Message;
        use crate::ubx::nav_time::{NavTimeGps, tests::payload as nav_payload};

        let frame = epoch_frame();
        let pieces = [
            Bytes(frame[..1].to_vec()),
            Bytes(Vec::new()),
            Bytes(frame[1..4].to_vec()),
            Bytes(frame[4..].to_vec()),
        ];
        let inputs: Vec<&dyn ConvertInput> = pieces.iter().map(|p| p as _).collect();
        let options = ConvertOptions::default();
        let result = collect(&inputs, InputFormat::Ubx, &options).unwrap();
        assert_eq!(result.with_data, [false, false, false, true]);
        assert_eq!(result.replay_offsets, [Some(0); 4]);
        assert_eq!(result.epochs[0].0, 3, "epoch belongs to discovery input");

        // NAV time has no event but ends preceding search span; it is before -ts.
        // NAV-TIMEGPS flags 3: src/rcv/ublox.c:581-584.
        let nav = Frame::new(
            NavTimeGps::CLASS,
            NavTimeGps::ID,
            nav_payload(10_000, 0, 2000, 3, 16),
        )
        .unwrap()
        .to_bytes();
        let first = Bytes([nav.clone(), frame[..4].to_vec()].concat());
        let tail = Bytes(frame[4..].to_vec());
        let mut options = options;
        options.start = Some(Time::from_gps_week(2000, 345_600.0).unwrap());
        let result = collect(&[&first, &tail], InputFormat::Ubx, &options).unwrap();
        assert_eq!(result.with_data, [false, true]);
        assert_eq!(result.replay_offsets, [Some(nav.len() as u64), Some(0)]);
        let seed = options.start.map(|start| start - 1.0);
        let mut replay = InputStream::new(InputFormat::Ubx, &options).unwrap();
        replay.set_time(seed);
        let offset = replay_offset(&result.with_data, &result.replay_offsets, 0).unwrap();
        replay.open(&first, 0, offset).unwrap();
        assert!(
            replay.next().unwrap().is_none(),
            "skipped zero-event NAV stays excluded"
        );
        assert_eq!(
            replay.decoder_time(),
            seed,
            "prefix cannot set decoder time"
        );
    }

    #[test]
    fn both_replays_reopen_first_and_middle_fragments() {
        use super::super::input::tests::epoch_frame;
        use super::super::write::{RinexOutputs, write_rinex};
        use std::{cell::Cell, io};

        struct ReopenInput {
            bytes: Bytes,
            opens: Cell<usize>,
            fail_on: usize,
        }
        impl ConvertInput for ReopenInput {
            fn name(&self) -> &str {
                "read-only-fragment"
            }
            fn open(&self) -> io::Result<Box<dyn io::Read + '_>> {
                self.opens.set(self.opens.get() + 1);
                if self.opens.get() == self.fail_on {
                    return Err(io::Error::other("fragment reopen failure"));
                }
                self.bytes.open()
            }
        }
        let frame = epoch_frame();
        for target in [0, 1] {
            for supplied_position in [false, true] {
                let pieces: Vec<_> = [&frame[..1], &frame[1..4], &frame[4..]]
                    .into_iter()
                    .enumerate()
                    .map(|(i, bytes)| ReopenInput {
                        bytes: Bytes(bytes.to_vec()),
                        opens: Cell::new(0),
                        fail_on: if i == target { 2 } else { usize::MAX },
                    })
                    .collect();
                let inputs: Vec<&dyn ConvertInput> = pieces.iter().map(|p| p as _).collect();
                let mut options = ConvertOptions::default();
                options.header.approx_position =
                    supplied_position.then_some(EcefPosition::from_raw([1.0; 3]));
                let result = scan(&inputs, InputFormat::Ubx, &options);
                if supplied_position {
                    let result = result.unwrap();
                    assert_eq!(pieces[target].opens.get(), 1, "approximation skipped");
                    let mut outputs = RinexOutputs::new();
                    assert!(matches!(
                        write_rinex(&inputs, &result, &mut outputs),
                        Err(Error::Io(_))
                    ));
                } else {
                    assert!(
                        matches!(result, Err(Error::Io(_))),
                        "approximation reopens fragment"
                    );
                }
                assert_eq!(pieces[target].opens.get(), 2);
            }
        }
    }

    #[test]
    fn rejected_candidate_discovery_replays_earlier_buffered_frames() {
        use super::super::input::tests::{read_input, rejected_candidate};
        use super::super::write::{RinexOutputs, write_rinex};
        use crate::rinex::read_obs;

        let (bytes, _) = rejected_candidate();
        let cut = bytes.len() - 1;
        for chunk in [1, bytes.len()] {
            let first = read_input(bytes[..cut].to_vec(), chunk);
            let tail = read_input(bytes[cut..].to_vec(), chunk);
            let inputs: [&dyn ConvertInput; 2] = [&first, &tail];
            let options = ConvertOptions::default();
            let collected = collect(&inputs, InputFormat::Ubx, &options).unwrap();
            assert_eq!(collected.with_data, [false, true]);
            assert_eq!(collected.replay_offsets, [Some(0), Some(0)]);
            assert_eq!(
                collected.epochs[0].0, 1,
                "discovery input owns earlier inner epoch"
            );
            let result = scan(&inputs, InputFormat::Ubx, &options).unwrap();
            let mut output = Vec::new();
            let mut outputs = RinexOutputs::new();
            outputs.observation = Some(&mut output);
            let counts = write_rinex(&inputs, &result, &mut outputs).unwrap();
            drop(outputs);
            let parsed = read_obs(output.as_slice()).unwrap();
            assert_eq!(counts.observation, 1);
            assert_eq!(parsed.epochs.len(), 1);
            assert_eq!(parsed.epochs[0].time.to_gps_week(), (2000, 345_600.0));
        }
    }

    #[test]
    fn pass_two_stops_after_empty_event_frame_before_next_read() {
        use super::super::input::tests::{Bytes, epoch_frame, read_input};
        use super::super::write::{RinexOutputs, write_rinex};

        let options = ConvertOptions::default();
        let original = Bytes(epoch_frame());
        let mut result = scan(&[&original], InputFormat::Ubx, &options).unwrap();
        // Seeded stream time reaches stop already; unknown valid poll has no event.
        // C checks stop for every message call (src/convrnx.c:1405-1408).
        result.options.end = result.first_time;
        let poll = Frame::poll(0x0a, 0x04).to_bytes();
        let mut input = read_input(poll.clone(), poll.len());
        input.error_after = Some(poll.len());
        let counts = write_rinex(&[&input], &result, &mut RinexOutputs::new()).unwrap();
        assert_eq!(counts.observation, 0, "stop before faulting next read");
    }

    #[test]
    fn fragment_replay_preserves_handover_equal_times_and_interval() {
        use super::super::write::{RinexOutputs, write_rinex};
        use crate::rinex::read_obs;
        use crate::ubx::{Message, rawx::Rawx};

        // C refuses only time < previous - tolerance, retaining equal times, then
        // screens interval (src/convrnx.c:1050-1057). Input times are whole seconds.
        let frame = |tow| {
            let mut message = rawx(1, vec![meas(0, 5)]);
            message.rcv_tow_s = tow;
            Frame::new(Rawx::CLASS, Rawx::ID, payload(&message))
                .unwrap()
                .to_bytes()
        };
        let base = 345_600.0;
        let a = frame(base);
        let b = frame(base + 1.0);
        let first = Bytes([a.clone(), b.clone()].concat());
        let middle = Bytes(a[..4].to_vec());
        let last = Bytes([a[4..].to_vec(), b, frame(base + 2.0)].concat());
        let inputs: [&dyn ConvertInput; 3] = [&first, &middle, &last];
        for (interval, seconds) in [
            (None, vec![0.0, 1.0, 1.0, 2.0]),
            (Some(2.0), vec![0.0, 2.0]),
        ] {
            let mut options = ConvertOptions {
                interval,
                ..ConvertOptions::default()
            };
            options.header.approx_position = Some(EcefPosition::from_raw([1.0; 3]));
            let scan = scan(&inputs, InputFormat::Ubx, &options).unwrap();
            let mut bytes = Vec::new();
            let mut outputs = RinexOutputs::new();
            outputs.observation = Some(&mut bytes);
            let counts = write_rinex(&inputs, &scan, &mut outputs).unwrap();
            drop(outputs);
            let parsed = read_obs(bytes.as_slice()).unwrap();
            let times: Vec<_> = parsed
                .epochs
                .iter()
                .map(|e| e.time.to_gps_week().1 - base)
                .collect();
            assert_eq!(times, seconds);
            assert_eq!(counts.observation, seconds.len());
            assert_eq!(scan.obs_header.first, parsed.epochs.first().unwrap().time);
            assert_eq!(scan.obs_header.last, parsed.epochs.last().unwrap().time);
        }
    }

    #[test]
    fn scan_refuses_an_option_word_of_c() {
        use std::cell::Cell;

        struct TrackedInput {
            input: Bytes,
            opens: Cell<usize>,
        }

        impl ConvertInput for TrackedInput {
            fn name(&self) -> &str {
                "testdata/raw/ubx_20080526.ubx"
            }

            fn open(&self) -> std::io::Result<Box<dyn std::io::Read + '_>> {
                self.opens.set(self.opens.get() + 1);
                self.input.open()
            }
        }

        // `-EPHALL` changes the output of C (`src/rcv/ublox.c:861`), so the scan names it
        // and opens nothing; the same public log scans with `-MULTICODE`.
        let input = TrackedInput {
            input: Bytes(include_bytes!("../../../../testdata/raw/ubx_20080526.ubx").to_vec()),
            opens: Cell::new(0),
        };
        let inputs: [&dyn ConvertInput; 1] = [&input];
        let mut options = ConvertOptions {
            receiver_options: "-MULTICODE".to_string(),
            ..ConvertOptions::default()
        };
        assert!(scan(&inputs, InputFormat::Ubx, &options).is_ok());
        assert!(input.opens.get() > 0);
        input.opens.set(0);
        options.receiver_options = "-MULTICODE -EPHALL".to_string();
        match scan(&inputs, InputFormat::Ubx, &options) {
            Err(Error::ReceiverOption { word, reason }) => {
                assert_eq!((word.as_str(), reason), ("-EPHALL", "not supported"));
            }
            other => panic!("expected a receiver option error: {:?}", other.map(|_| ())),
        }
        assert_eq!(input.opens.get(), 0);
    }

    #[test]
    fn the_scan_sees_the_signal_of_c_in_a_shared_slot() {
        // GPS L5 I (sigId 6) and L5 Q (sigId 7) share a slot; the later signal replaces the
        // earlier one, code and values included. The later one has a pseudorange only, so
        // the kind is code only and the code is `L5Q`. Source: `src/rcv/ublox.c:456-457`,
        // `534-541`; `src/convrnx.c:788-802`.
        let first = RawxMeasurement {
            sig_id: 6,
            ..meas(0, 5)
        };
        let second = RawxMeasurement {
            sig_id: 7,
            cp_valid: false,
            do_hz: 0.0,
            cno_dbhz: 0,
            ..meas(0, 5)
        };
        let message = rawx(1, vec![first, second]);
        let frame = Frame::new(0x02, 0x15, payload(&message)).unwrap();
        let input = Bytes(frame.to_bytes());
        let inputs: [&dyn ConvertInput; 1] = [&input];
        let options = ConvertOptions {
            receiver_options: "-MULTICODE".to_string(),
            ..ConvertOptions::default()
        };
        let result = scan(&inputs, InputFormat::Ubx, &options).unwrap();
        assert_eq!(
            result.seen_codes(),
            [(
                System::Gps,
                Code::L5Q,
                ObsKinds::new(true, false, false, false)
            )]
        );
    }

    /// The GPS record of the sample words, for a satellite.
    fn gps_record(prn: u8) -> Ephemeris {
        let satellite = Satellite::new(System::Gps, prn).unwrap();
        let (sf1, sf2, sf3, _) = sample_words();
        let mut decoder = GpsLnav::new();
        decoder.push(satellite, &sf1, now());
        decoder.push(satellite, &sf2, now());
        match decoder.push(satellite, &sf3, now()) {
            Some(NavEvent::Ephemeris(record)) => record,
            other => panic!("expected an ephemeris, got {other:?}"),
        }
    }

    /// The GLONASS record of the sample words, slot 5.
    fn glonass_record() -> GlonassEphemeris {
        let satellite = Satellite::new(System::Glonass, 5).unwrap();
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

    #[test]
    fn the_replay_store_holds_the_last_record_of_each_satellite() {
        // C keeps one record for each satellite and the last one wins
        // (`src/rcv/ublox.c:868`, `990`, `1155`). The selection rules are those of
        // `seleph` (`src/ephemeris.c:442-463`: Galileo skips a record with `toe` at or
        // after the time) and `selgeph` (`MAXDTOE_GLO` 1800 s, `src/rtklib.h:266`).
        // (a) GPS: the later record replaces the earlier one.
        let first = gps_record(5);
        let t0 = first.toe;
        let mut store = ReplayStore::default();
        assert!(store.take(NavEvent::Ephemeris(first.clone())));
        let later = Ephemeris {
            toe: t0 + 7200.0,
            toc: first.toc + 7200.0,
            ..first.clone()
        };
        assert!(store.take(NavEvent::Ephemeris(later)));
        let navigation = store.navigation();
        assert_eq!(navigation.ephemerides().len(), 1);
        let satellite = Satellite::new(System::Gps, 5).unwrap();
        let chosen = navigation.select(satellite, t0 + 60.0).unwrap();
        assert_eq!(chosen.toe, t0 + 7200.0);

        // (b) Galileo: a record with toe after the time is skipped; the record before
        // the time is gone, so there is none.
        let galileo = Satellite::new(System::Galileo, 11).unwrap();
        let time = t0 + 3600.0;
        let mut store = ReplayStore::default();
        for toe in [time - 600.0, time + 600.0] {
            store.take(NavEvent::Ephemeris(Ephemeris {
                satellite: galileo,
                toe,
                ..first.clone()
            }));
        }
        assert!(store.navigation().select(galileo, time).is_none());

        // (c) GLONASS: the later record replaces the earlier one.
        let base = glonass_record();
        let t1 = base.toe;
        let mut store = ReplayStore::default();
        store.take(NavEvent::GlonassEphemeris(base.clone()));
        store.take(NavEvent::GlonassEphemeris(GlonassEphemeris {
            toe: t1 + 1800.0,
            ..base.clone()
        }));
        let navigation = store.navigation();
        let chosen = navigation
            .select_glonass(base.satellite, t1 + 60.0)
            .unwrap();
        assert_eq!(chosen.toe, t1 + 1800.0);
    }

    #[test]
    fn rtcm_replay_keeps_both_galileo_sets_and_safe_sbas_drop() {
        // Source rules: C primary array then F/NAV (src/rtcm3.c:1374,1455),
        // later tie wins (src/ephemeris.c:462), first delay (src/pntpos.c:89-92).
        let mut inav = gps_record(5);
        inav.satellite = Satellite::new(System::Galileo, 5).unwrap();
        inav.code = (1 << 0) | (1 << 2) | (1 << 9);
        inav.ttr = inav.toe + 20.0;
        inav.group_delay = rtklib2_core::ephemeris::GroupDelay::Galileo {
            e1_e5a: 1e-9,
            e1_e5b: 2e-9,
        };
        let mut fnav = inav.clone();
        fnav.code = (1 << 1) | (1 << 8);
        fnav.ttr = inav.toe + 10.0;
        fnav.group_delay = rtklib2_core::ephemeris::GroupDelay::Galileo {
            e1_e5a: 3e-9,
            e1_e5b: 0.0,
        };
        let mut store = ReplayStore {
            decoder_order: true,
            ..ReplayStore::default()
        };
        store.take(NavEvent::Ephemeris(fnav.clone()));
        store.take(NavEvent::Ephemeris(inav.clone()));
        let navigation = store.navigation();
        assert_eq!(navigation.ephemerides(), [inav.clone(), fnav.clone()]);
        assert_eq!(
            navigation.select(inav.satellite, inav.toe + 100.0),
            Some(&fnav)
        );
        assert_eq!(
            navigation
                .satellite_state(inav.satellite, inav.toe + 100.0, 2.0e7)
                .unwrap()
                .group_delay,
            inav.group_delay
        );
        let mut sbas = inav;
        sbas.satellite = Satellite::new(System::Sbas, 120).unwrap();
        assert!(
            !store.take(NavEvent::Ephemeris(sbas)),
            "safe drop: KD-CW5 of crate::convert::write"
        );
        assert_eq!(store.navigation(), navigation);
    }

    // Recorded C native attempts and header, commands.txt: Decoder slots and positioning.
    // ReplayStore retains actual decoder navigation; each attempt starts at zero as C.
    #[test]
    fn decoder_native_position_equals_c() {
        use crate::rtcm3::{Rtcm3Decoder, Rtcm3Options, Rtcm3Output, Rtcm3Reader};
        let expected = include_str!("../../../../testdata/reference/decoder_slots/native.txt");
        assert_eq!(
            expected
                .lines()
                .map(|line| line.split_whitespace().next().unwrap())
                .collect::<Vec<_>>(),
            ["default", "code_options", "absent_code"]
        );
        for line in expected.lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            let text = match fields[0] {
                "default" => "",
                "code_options" => "-GL2X -RL1P",
                "absent_code" => "-GL1W",
                _ => unreachable!(),
            };
            let calls: usize = fields[1].parse().unwrap();
            let errors: usize = fields[2].parse().unwrap();
            let position: [f64; 3] = std::array::from_fn(|i| fields[i + 3].parse().unwrap());
            let mut reader = Rtcm3Reader::new();
            reader.push(include_bytes!(
                "../../../../testdata/rtcm/GMSD7_20121014_bdt.rtcm3"
            ));
            let mut decoder = Rtcm3Decoder::new();
            decoder.set_time(
                Time::from_calendar(CalendarFields::from_raw([
                    2012.0, 10.0, 13.0, 23.0, 59.0, 44.0,
                ]))
                .unwrap(),
            );
            decoder.set_options(Rtcm3Options::from_options(text).unwrap());
            let mut store = ReplayStore::default();
            let mut attempts = 0;
            let mut solved = None;
            while let Some(frame) = reader.next_frame() {
                match decoder.decode_frame(&frame).unwrap() {
                    Rtcm3Output::Navigation(event) => {
                        store.take(event);
                    }
                    Rtcm3Output::Epoch(epoch) => {
                        attempts += 1;
                        let mut options = SppOptions::default();
                        options.systems = ALL.to_vec();
                        if let Ok(solution) = Spp::new(options).solve(&epoch, &store.navigation()) {
                            solved = Some(solution);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            assert_eq!(attempts, calls, "{}: C native attempts", fields[0]);
            assert_eq!(
                solved.is_none(),
                errors == calls,
                "{}: C native result",
                fields[0]
            );
            if let Some(solution) = solved {
                // C header %.4f, rinex.c:2324-2325: existing 1e-4 m print bound.
                for (value, c_value) in solution.position.as_array().iter().zip(position) {
                    assert!(
                        (value - c_value).abs() <= 1e-4,
                        "C native header coordinate"
                    );
                }
            }
        }
    }
}
