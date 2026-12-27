//! Checks of the live RTK session (`rtklib2_stream::rtk_session`) against stored output of
//! the C program and against direct calls of the engine.
//!
//! * P1, P2: the session on the epochs of a stored run gives the lines of the C program
//!   (`testdata/reference/commands.txt`, the runs `move_default` and `gps_ar_default`).
//! * P3, P4: the byte input. The epochs and ephemerides of the public pair of
//!   `move_default` are written as u-blox RXM-RAWX and RTCM 3 frames. These bytes are
//!   made up from public values; the expected values are those of the engine with the
//!   epochs of separate decoders, not those of the C program.
//! * P5: several systems, with the navigation records in the order of their transmission.
//! * L1: the post-processing of the engine on the files of each local RTK set against the
//!   `.pos` files of the C program, up to the first epoch that a known difference of the
//!   engine can reach (KD-RK8, KD-RK10 of `rtklib2_core::rtk`).
//! * L2: the session on the same epochs against that post-processing.
//!
//! The inputs of the runs are RINEX files, so they go into the session as decoded events.
//! The tests that start with `local_` read the local files of every RTK set of the record
//! (`run_rtk_sets`). They are ignored and run only with `--ignored` and the variable
//! `RTKLIB2_LOCAL_TESTDATA`. They print counts only; a failing check writes only its
//! location (see `quiet_panics`). They compare with `assert!` and a fixed text, and no
//! type that holds local values derives `Debug`.
//!
//! No test here says anything about accuracy. Each assert message starts with the id of
//! its check; search the id in this file to find the check.

#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[path = "../../rtklib2-formats/tests/local_record/mod.rs"]
mod local_record;
#[path = "../../rtklib2-formats/tests/rtk_harness/mod.rs"]
mod rtk_harness;

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, PosLine, RTK_DEFAULT_RUN, RTK_MOVE_RUN,
    RTK_RATIO_BOUND, TIME_BOUND, assert_pos_values, compare_pos_line, parse_pos_lines,
    read_rtk_run_file,
};
use local_record::{
    Checked, LocalSet, rtk_reference_relative, rtk_rtcm_relative, rtk_run_lines, rtk_ubx_relative,
    run_rtk_sets,
};
use rtk_harness::{check_whole_c_text, read_rtk_run};
use rtklib2_core::Error;
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::post::{PostInput, PostOptions, process};
use rtklib2_core::rtk::{ResidualKind, Rtk, RtkOptions};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::spp::{Solution, SolutionStatus};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::navmsg::sbas::SbasNav;
use rtklib2_formats::options::read_options_file;
use rtklib2_formats::raw::RawEvent;
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};
use rtklib2_formats::rtcm3::{
    Rtcm3Decoder, Rtcm3Encoder, Rtcm3Frame, Rtcm3Output, Rtcm3Reader, StationInfo,
};
use rtklib2_formats::ubx::decoder::UbxDecoder;
use rtklib2_formats::ubx::{Frame, FrameReader};
use rtklib2_stream::rtk_session::{BasePosition, RtkSession, RtkSessionEvent, RtkSessionOptions};
use std::ops::ControlFlow;

/// The order rule of the tests: a base epoch is pushed before a rover epoch when it is at
/// most this much after it (s). So a base epoch also goes with a rover epoch that is
/// stamped a few milliseconds before it.
const ORDER_MARGIN: f64 = 0.025;

/// What the session gave for one rover epoch.
struct Step {
    result: Result<Solution, Error>,
    base: Option<Time>,
}

/// All navigation data, as rover events.
fn push_navigation(session: &mut RtkSession, nav: &Navigation) {
    let mut out = Vec::new();
    let klobuchar = nav.klobuchar().copied().map(NavEvent::Klobuchar);
    let records = nav.ephemerides().iter().cloned();
    let glonass = nav.glonass_ephemerides().iter().cloned();
    for event in klobuchar
        .into_iter()
        .chain(records.map(NavEvent::Ephemeris))
        .chain(glonass.map(NavEvent::GlonassEphemeris))
    {
        session.push_rover_event(RawEvent::Navigation(event), &mut out);
    }
    assert!(session.stopped().is_none(), "the records fit the store");
}

/// The station position, as a base event.
fn push_station(session: &mut RtkSession, position: EcefPosition) {
    let mut station = StationInfo::default();
    station.position = position;
    session.push_base_event(RawEvent::Station(station), &mut Vec::new());
}

/// The epochs as events: before each rover epoch, the base epochs up to `ORDER_MARGIN`
/// after it.
fn replay(session: &mut RtkSession, rover: &[ObsEpoch], base: &[ObsEpoch]) -> Vec<Step> {
    let mut base = base.iter().peekable();
    let mut steps = Vec::new();
    let mut out = Vec::new();
    for epoch in rover {
        while let Some(next) = base.next_if(|next| next.time - epoch.time <= ORDER_MARGIN) {
            session.push_base_event(RawEvent::Epoch(next.clone()), &mut out);
        }
        out.clear();
        session.push_rover_event(RawEvent::Epoch(epoch.clone()), &mut out);
        match out.pop() {
            Some(RtkSessionEvent::Epoch { result, base, .. }) => {
                steps.push(Step { result, base });
            }
            _ => panic!("no epoch event"),
        }
    }
    steps
}

/// The values of each solution against its line of the stored C output.
fn check_lines(id: &str, run: &str, steps: &[Step], wanted: usize, fixed_wanted: usize) {
    let mut lines = parse_pos_lines(&read_rtk_run_file(run, ".pos"));
    lines.truncate(wanted);
    assert_eq!((steps.len(), lines.len()), (wanted, wanted), "{id} lines");
    let mut fixed = 0;
    let mut largest = Largest::default();
    let mut solutions = Vec::new();
    for (index, (step, line)) in steps.iter().zip(&lines).enumerate() {
        let solution = step
            .result
            .as_ref()
            .unwrap_or_else(|error| panic!("{id} epoch {index}: {error}"));
        assert_pos_values(
            &format!("{id} "),
            index,
            solution,
            line,
            &mut largest,
            POSITION_BOUND,
            DEVIATION_BOUND,
        );
        let age = solution.age.expect("an age");
        assert_eq!(
            format!("{age:.2}"),
            format!("{:.2}", line.age),
            "{id} {index}"
        );
        let ratio = solution.ratio.unwrap_or(0.0);
        assert!(
            (ratio - line.ratio).abs() <= RTK_RATIO_BOUND,
            "{id} epoch {index}: ratio {ratio}"
        );
        fixed += usize::from(solution.status == SolutionStatus::Fix);
        solutions.push(solution);
    }
    assert_eq!(fixed, fixed_wanted, "{id} fixed epochs");
    if wanted == parse_pos_lines(&read_rtk_run_file(run, ".pos")).len() {
        check_whole_c_text(run, &solutions);
    }
}

/// P1: a moving receiver, one epoch each second, default options, the base position from
/// a station event. A build with debug assertions takes the first 45 epochs.
#[test]
fn the_session_gives_the_c_lines_on_a_moving_receiver() {
    let (wanted, fixed) = if cfg!(debug_assertions) {
        (45, 4)
    } else {
        (300, 89)
    };
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session = RtkSession::new(RtkSessionOptions::default()).expect("options");
    push_navigation(&mut session, &run.nav);
    push_station(&mut session, run.base_position);
    let steps = replay(&mut session, &run.rover[..wanted], &run.base);
    check_lines("P1", RTK_MOVE_RUN, &steps, wanted, fixed);
}

/// P2: data each 30 s with a fixed base position.
#[test]
fn a_fixed_base_position_gives_the_c_lines() {
    let run = read_rtk_run(RTK_DEFAULT_RUN);
    let mut options = RtkSessionOptions::default();
    options.base_position = BasePosition::Fixed(run.base_position);
    let mut session = RtkSession::new(options).expect("options");
    push_navigation(&mut session, &run.nav);
    let steps = replay(&mut session, &run.rover, &run.base);
    assert!(steps.iter().all(|step| step.base.is_some()), "P2 base");
    check_lines("P2", RTK_DEFAULT_RUN, &steps, 120, 116);
}

/// The epochs of the byte tests.
const BYTE_EPOCHS: usize = 45;
/// The delay of the base in the second order of the byte tests (s).
const BASE_DELAY: f64 = 0.5;
/// The piece sizes of P4.
const PIECE_SIZES: [usize; 4] = [1, 7, 100, 4096];

/// An RXM-RAWX frame (header of 16 bytes, 32 bytes for each signal) with the signals of
/// GPS (1C; the second signal as 2L), Galileo (1C, 7Q) and BeiDou (2I, 7I) of the epoch.
/// `lock_ms` rises from epoch to epoch, so the decoder sees no slip from it.
fn rawx_frame(epoch: &ObsEpoch, lock_ms: u16) -> Frame {
    let code = |name: &str| Code::from_rinex(name).expect("a code");
    let signals = [
        (System::Gps, code("1C"), 0_u8, 0_u8),
        (System::Gps, code("2W"), 0, 3),
        (System::Galileo, code("1C"), 2, 0),
        (System::Galileo, code("7Q"), 2, 6),
        (System::BeiDou, code("2I"), 3, 0),
        (System::BeiDou, code("7I"), 3, 2),
    ];
    let mut measurements = Vec::new();
    let mut count = 0_u8;
    for record in &epoch.satellites {
        let system = record.satellite.system();
        for signal in &record.signals {
            let Some(&(_, _, gnss, sig)) = signals
                .iter()
                .find(|(of, code, _, _)| *of == system && *code == signal.code)
            else {
                continue;
            };
            let valid =
                u8::from(signal.pseudorange.is_some()) | (u8::from(signal.phase.is_some()) * 0x06);
            measurements.extend(signal.pseudorange.unwrap_or(0.0).to_le_bytes());
            measurements.extend(signal.phase.unwrap_or(0.0).to_le_bytes());
            measurements.extend((signal.doppler.unwrap_or(0.0) as f32).to_le_bytes());
            let prn = record.satellite.prn();
            measurements.extend([gnss, prn, sig, 0]);
            measurements.extend(lock_ms.to_le_bytes());
            // C/N0 45 dB-Hz and the smallest deviations; all made up.
            measurements.extend([45, 1, 1, 1, valid, 0]);
            count += 1;
        }
    }
    let (week, tow) = epoch.time.to_gps_week();
    let mut payload = tow.to_le_bytes().to_vec();
    payload.extend(u16::try_from(week).expect("a week").to_le_bytes());
    payload.extend([18, count, 0, 1, 0, 0]);
    payload.extend(measurements);
    Frame::new(0x02, 0x15, payload).expect("a frame")
}

/// The MSM7 frames of GPS, Galileo and BeiDou of a base epoch. Each signal gets the slot
/// of its frequency.
fn msm_frames(encoder: &mut Rtcm3Encoder, epoch: &ObsEpoch) -> Vec<Rtcm3Frame> {
    let numbers = [
        (System::Gps, 1077),
        (System::Galileo, 1097),
        (System::BeiDou, 1127),
    ];
    let mut epoch = epoch.clone();
    epoch
        .satellites
        .retain(|record| numbers.iter().any(|n| n.0 == record.satellite.system()));
    for record in &mut epoch.satellites {
        let system = record.satellite.system();
        let mut used = Vec::new();
        record.signals.retain_mut(|signal| {
            signal.source_slot = signal.code.frequency_index(system);
            let fresh = signal.source_slot.is_some() && !used.contains(&signal.source_slot);
            used.push(signal.source_slot);
            fresh
        });
    }
    let present: Vec<_> = numbers
        .into_iter()
        .filter(|(system, _)| {
            let of = |record: &rtklib2_core::obs::SatObs| record.satellite.system() == *system;
            epoch.satellites.iter().any(of)
        })
        .collect();
    encoder.set_observations(epoch).expect("observations");
    let mut frames = Vec::new();
    for (index, (_, number)) in present.iter().enumerate() {
        let sync = index + 1 < present.len();
        frames.extend(encoder.encode_msm(*number, sync).expect("frames"));
    }
    frames
}

/// The station message and the ephemeris messages 1019, 1042 and 1046 of the run.
fn base_head(nav: &Navigation, position: EcefPosition) -> Vec<Rtcm3Frame> {
    let mut encoder = Rtcm3Encoder::new();
    let mut station = StationInfo::default();
    station.position = position;
    encoder.set_station(station);
    let mut frames = vec![encoder.encode(1006, false).expect("1006")];
    for record in nav.ephemerides() {
        let number = match record.satellite.system() {
            System::Gps => 1019,
            System::BeiDou => 1042,
            // An F/NAV record (bit 1 or bit 8 of the data source) is left out.
            System::Galileo if record.code & 0x102 == 0 => 1046,
            _ => continue,
        };
        encoder.set_ephemeris(record.clone());
        frames.push(encoder.encode(number, false).expect("ephemeris"));
    }
    frames
}

/// The input of the byte tests: the frames of the base that come first, then for each
/// rover epoch the frames of the base epochs that came since the last one, and the rover
/// frame.
struct ByteInput {
    first_time: Time,
    head: Vec<Rtcm3Frame>,
    groups: Vec<(Vec<Vec<Rtcm3Frame>>, Frame)>,
}

/// The input with a base epoch pushed when it is at most `margin` after the rover epoch.
fn byte_input(margin: f64) -> ByteInput {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut encoder = Rtcm3Encoder::new();
    let mut base = run.base.iter().peekable();
    let mut groups = Vec::new();
    for (index, epoch) in run.rover.iter().take(BYTE_EPOCHS).enumerate() {
        let mut frames = Vec::new();
        while let Some(next) = base.next_if(|next| next.time - epoch.time <= margin) {
            frames.push(msm_frames(&mut encoder, next));
        }
        let lock = u16::try_from(1000 * (index + 1)).expect("a lock time");
        groups.push((frames, rawx_frame(epoch, lock)));
    }
    ByteInput {
        first_time: run.rover[0].time,
        head: base_head(&run.nav, run.base_position),
        groups,
    }
}

/// How the input goes into the session.
#[derive(Clone, Copy, Debug)]
enum Way {
    Bytes(usize),
    Frames,
    Events,
}

/// The decoders of one path to the session.
struct Decoders {
    rover: UbxDecoder,
    base: Rtcm3Decoder,
}

impl Decoders {
    fn new(time: Time) -> Decoders {
        let mut base = Rtcm3Decoder::new();
        base.set_time(time);
        Decoders {
            rover: UbxDecoder::new(),
            base,
        }
    }

    fn rover(&mut self, frame: &Frame) -> Vec<RawEvent> {
        let mut events = Vec::new();
        self.rover.push_frame(frame, &mut events);
        events
    }

    fn base(&mut self, frame: &Rtcm3Frame) -> Option<RawEvent> {
        match self.base.decode_frame(frame).expect("a good frame") {
            Rtcm3Output::Epoch(epoch) => Some(RawEvent::Epoch(epoch)),
            Rtcm3Output::Navigation(event) => Some(RawEvent::Navigation(event)),
            Rtcm3Output::Station(station) => Some(RawEvent::Station(station)),
            _ => None,
        }
    }
}

/// All events of the session for the input.
fn run_session(input: &ByteInput, way: Way) -> Vec<RtkSessionEvent> {
    let mut session = RtkSession::new(RtkSessionOptions::default()).expect("options");
    session.set_base_time(input.first_time);
    let mut decoders = Decoders::new(input.first_time);
    let mut out = Vec::new();
    let base = |session: &mut RtkSession,
                decoders: &mut Decoders,
                frames: &[Rtcm3Frame],
                out: &mut Vec<RtkSessionEvent>| {
        match way {
            Way::Bytes(size) => {
                let bytes: Vec<u8> = frames.iter().flat_map(Rtcm3Frame::to_bytes).collect();
                for piece in bytes.chunks(size) {
                    session.push_base_bytes(piece, out);
                }
            }
            Way::Frames => {
                for frame in frames {
                    session.push_base_frame(frame, out);
                }
            }
            Way::Events => {
                for frame in frames {
                    if let Some(event) = decoders.base(frame) {
                        session.push_base_event(event, out);
                    }
                }
            }
        }
    };
    base(&mut session, &mut decoders, &input.head, &mut out);
    for (epochs, rover) in &input.groups {
        for frames in epochs {
            base(&mut session, &mut decoders, frames, &mut out);
        }
        match way {
            Way::Bytes(size) => {
                for piece in rover.to_bytes().chunks(size) {
                    session.push_rover_bytes(piece, &mut out);
                }
            }
            Way::Frames => session.push_rover_frame(rover, &mut out),
            Way::Events => {
                for event in decoders.rover(rover) {
                    session.push_rover_event(event, &mut out);
                }
            }
        }
    }
    out
}

/// P3: the session gives for each rover epoch exactly the result of the engine with the
/// pairs that follow from the times, with a base age of 0 and of 1 s, and one event for
/// each base epoch.
#[test]
fn the_byte_input_gives_the_results_of_the_engine() {
    for (margin, age) in [(ORDER_MARGIN, 0.0), (-BASE_DELAY, 1.0)] {
        let input = byte_input(margin);
        let mut decoders = Decoders::new(input.first_time);
        let (mut records, mut position) = (Vec::new(), None);
        for frame in &input.head {
            match decoders.base(frame) {
                Some(RawEvent::Navigation(NavEvent::Ephemeris(record))) => records.push(record),
                Some(RawEvent::Station(station)) => position = Some(station.position),
                _ => panic!("P3 the head has ephemerides and a station"),
            }
        }
        let position = position.expect("P3 a station");
        let nav = Navigation::new(records, None);
        let (mut rovers, mut bases) = (Vec::new(), Vec::new());
        for (frames, rover) in &input.groups {
            for epoch_frames in frames {
                for frame in epoch_frames {
                    if let Some(RawEvent::Epoch(epoch)) = decoders.base(frame) {
                        bases.push(epoch);
                    }
                }
            }
            for event in decoders.rover(rover) {
                if let RawEvent::Epoch(epoch) = event {
                    rovers.push(epoch);
                }
            }
        }
        assert_eq!(rovers.len(), BYTE_EPOCHS, "P3 rover epochs");

        let events = run_session(&input, Way::Frames);
        let results: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                RtkSessionEvent::Epoch { result, base, .. } => Some((result, *base)),
                _ => None,
            })
            .collect();
        let base_events: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                RtkSessionEvent::BaseEpoch { time, .. } => Some(*time),
                _ => None,
            })
            .collect();
        let base_times: Vec<_> = bases.iter().map(|base| base.time).collect();
        assert_eq!(base_events, base_times, "P3 one event for each base epoch");
        assert_eq!(results.len(), BYTE_EPOCHS, "P3 results");

        let mut engine = Rtk::new(RtkOptions::default()).expect("options");
        for (index, (rover, (result, base_time))) in rovers.iter().zip(results).enumerate() {
            let pair = bases.iter().rfind(|base| base.time - rover.time <= margin);
            let empty = ObsEpoch {
                time: rover.time,
                satellites: Vec::new(),
                code_selection: None,
            };
            let expected = engine.solve(rover, pair.unwrap_or(&empty), &position, &nav);
            assert_eq!(
                base_time,
                pair.map(|base| base.time),
                "P3 base of epoch {index}"
            );
            assert_eq!(bits(result), bits(&expected), "P3 epoch {index}");
            if index >= 2 {
                let solution = result.as_ref().expect("P3 a solution from epoch 2 on");
                let found = solution.age.expect("P3 an age");
                assert!((found - age).abs() < 0.05, "P3 age {found}");
            }
        }
    }
}

/// The exact text of a value: every digit of every number, and the sign of a zero.
fn bits<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

/// P4: pieces of any size, frames and events give the same event lists.
#[test]
fn every_way_of_input_gives_the_same_events() {
    for margin in [ORDER_MARGIN, -BASE_DELAY] {
        let input = byte_input(margin);
        let expected = bits(&run_session(&input, Way::Frames));
        for way in PIECE_SIZES.map(Way::Bytes).into_iter().chain([Way::Events]) {
            assert!(bits(&run_session(&input, way)) == expected, "P4 {way:?}");
        }
    }
}

/// The options of P5: five systems.
fn five_systems() -> RtkOptions {
    let mut options = RtkOptions::default();
    options.systems = vec![
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::Qzss,
        System::BeiDou,
    ];
    options
}

/// P5: five systems, the navigation records in the order of their transmission, each
/// before the first epoch at or after it. A build with debug assertions takes the first 20
/// epochs.
#[test]
fn five_systems_with_records_in_time_order_follow_the_engine() {
    let run = read_rtk_run("multi_kin");
    let wanted = if cfg!(debug_assertions) {
        20
    } else {
        run.rover.len()
    };
    let mut records: Vec<(Time, NavEvent)> = run
        .nav
        .ephemerides()
        .iter()
        .map(|record| (record.ttr, NavEvent::Ephemeris(record.clone())))
        .chain(
            run.nav
                .glonass_ephemerides()
                .iter()
                .map(|record| (record.tof, NavEvent::GlonassEphemeris(record.clone()))),
        )
        .collect();
    records.sort_by(|a, b| (a.0 - b.0).total_cmp(&0.0));
    let mut records = records.into_iter().peekable();

    let mut options = RtkSessionOptions::default();
    options.rtk = five_systems();
    options.base_position = BasePosition::Fixed(run.base_position);
    let mut session = RtkSession::new(options).expect("options");
    let klobuchar = run.nav.klobuchar().copied();
    if let Some(value) = klobuchar {
        let event = RawEvent::Navigation(NavEvent::Klobuchar(value));
        session.push_rover_event(event, &mut Vec::new());
    }
    let mut nav = Navigation::new(Vec::new(), klobuchar);
    let mut engine = Rtk::new(five_systems()).expect("options");
    let mut base = run.base.iter().peekable();
    let mut held: Option<&ObsEpoch> = None;
    let mut solved = 0;
    let mut others_used = false;
    for (index, rover) in run.rover.iter().take(wanted).enumerate() {
        let mut out = Vec::new();
        while let Some((_, record)) = records.next_if(|(time, _)| *time - rover.time <= 0.0) {
            match &record {
                NavEvent::Ephemeris(record) => nav.insert(record.clone()),
                NavEvent::GlonassEphemeris(record) => nav.insert_glonass(record.clone()),
                _ => {}
            }
            session.push_rover_event(RawEvent::Navigation(record), &mut out);
        }
        while let Some(next) = base.next_if(|next| next.time - rover.time <= ORDER_MARGIN) {
            session.push_base_event(RawEvent::Epoch(next.clone()), &mut out);
            held = Some(next);
        }
        out.clear();
        session.push_rover_event(RawEvent::Epoch(rover.clone()), &mut out);
        let Some(RtkSessionEvent::Epoch { result, .. }) = out.pop() else {
            panic!("P5 no epoch event");
        };
        let held = held.expect("P5 a base epoch");
        let expected = engine.solve(rover, held, &run.base_position, &nav);
        assert_eq!(bits(&result), bits(&expected), "P5 epoch {index}");
        solved += usize::from(result.is_ok());
        others_used |= session.rtk().satellites().iter().any(|status| {
            status.satellite.system() != System::Gps
                && status.frequencies.iter().any(|frequency| frequency.valid)
        });
    }
    assert!(solved > wanted / 2, "P5 solutions");
    assert!(others_used, "P5 satellites of other systems are used");
}

/// The four runs of a local RTK set: the name of the `.pos` file, the count of the record
/// with its number of lines, GPS only, and the thinned base data.
const LOCAL_RUNS: [(&str, &str, bool, bool); 4] = [
    ("rtk_all", "R08", false, false),
    ("rtk_gps", "R09", true, false),
    ("rtk_late_all", "R10", false, true),
    ("rtk_late_gps", "R11", true, true),
];

/// The solution lines of a `.pos` text. A time as a calendar date and a time of day (the
/// default of the C program) is turned into week and time of week.
fn gpst_lines(text: &str) -> Vec<PosLine> {
    let turned: Vec<String> = text
        .lines()
        .filter(|line| !line.starts_with('%') && !line.trim().is_empty())
        .map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let (Some(date), Some(clock)) = (words.first(), words.get(1)) else {
                return line.to_string();
            };
            if !date.contains('/') {
                return line.to_string();
            }
            let mut fields = [0.0_f64; 6];
            let parts = date.split('/').chain(clock.split(':'));
            for (field, part) in fields.iter_mut().zip(parts) {
                *field = part.parse().unwrap_or(f64::NAN);
            }
            let time = Time::from_calendar(CalendarFields::from_raw(fields));
            assert!(time.is_ok(), "a calendar time of a solution line");
            let Ok(time) = time else {
                return String::new();
            };
            let (week, tow) = time.to_gps_week();
            let rest = words.get(2..).unwrap_or_default().join(" ");
            format!("{week} {tow:.3} {rest}")
        })
        .collect();
    parse_pos_lines(&turned.join("\n"))
}

/// The files of one run of a local RTK set.
struct LocalRun {
    rover: Vec<ObsEpoch>,
    base: Vec<ObsEpoch>,
    nav: Navigation,
    position: EcefPosition,
    options: RtkOptions,
}

/// Reads the files of a run. The options of the option file must be the defaults, and
/// only the position type of the base may be a value that the engine does not take.
fn read_local_run(set: &LocalSet, gps: bool, late: bool) -> LocalRun {
    let file = |ending: &str| set.file(&rtk_reference_relative(set.name(), ending));
    let observations = |ending: &str| {
        let read = read_obs_file(file(ending));
        assert!(read.is_ok(), "an observation file can be read");
        read.ok()
    };
    let rover = observations("rover.obs");
    let base = observations(if late { "base_2s.obs" } else { "base.obs" });
    let nav = read_nav_file(file("rover.nav"));
    let conf = read_options_file(file("rtk.conf"));
    assert!(
        nav.is_ok() && conf.is_ok(),
        "the files of the run can be read"
    );
    let (Some(rover), Some(base), Ok(nav), Ok((conf, _))) = (rover, base, nav, conf) else {
        panic!("the files of the run");
    };
    let (mut options, unsupported) = conf.rtk_options();
    assert!(
        options == RtkOptions::default(),
        "the options are the defaults"
    );
    assert!(
        unsupported.iter().all(|value| value.key == "ant2-postype"),
        "no other value that the engine does not take"
    );
    if gps {
        options.systems = vec![System::Gps];
    }
    let position = base.station.position;
    assert!(position.is_some(), "the base header has a position");
    let Some(position) = position else {
        panic!("no position");
    };
    LocalRun {
        rover: rover.epochs,
        base: base.epochs,
        nav,
        position,
        options,
    }
}

/// The group of a system in the double differences; GPS and SBAS share one.
fn group(system: System) -> System {
    match system {
        System::Sbas => System::Gps,
        other => other,
    }
}

/// The margin of the elevations in the test for KD-RK8 (rad).
const ELEVATION_MARGIN: f64 = 1e-6;

/// Whether a known difference of the engine can reach this epoch, from the views of the
/// engine after its solve. It can say so too early, not too late.
///
/// * KD-RK10: a base record that is also in the rover epoch has the half-cycle flag in
///   frequency slot 0 or 1.
/// * KD-RK8: for one system group and frequency, a common satellite has the slip flag, and
///   no satellite without a slip in a double difference row is sure to replace it as the
///   reference of C: none has a lower number, and none has an elevation that is higher by
///   the margin. Also when there is no such satellite. The phase rows and the code rows are
///   looked at each on their own, as C chooses a reference for each.
fn difference_can_reach(rtk: &Rtk, rover: &ObsEpoch, base: &ObsEpoch) -> bool {
    let in_rover = |satellite: Satellite| {
        rover
            .satellites
            .iter()
            .any(|record| record.satellite == satellite)
    };
    let half_cycle = base.satellites.iter().any(|record| {
        let system = record.satellite.system();
        in_rover(record.satellite)
            && record.signals.iter().any(|signal| {
                signal.lli & 2 != 0 && matches!(signal.code.frequency_index(system), Some(0 | 1))
            })
    });
    if half_cycle {
        return true;
    }
    let views = rtk.satellites();
    let view = |satellite: Satellite| views.iter().find(|view| view.satellite == satellite);
    let mask = rtk.options().elevation_mask - ELEVATION_MARGIN;
    let common = base
        .satellites
        .iter()
        .map(|record| record.satellite)
        .filter(|&satellite| in_rover(satellite));
    for satellite in common {
        let Some(this) = view(satellite) else {
            continue;
        };
        let Some(elevation) = this.elevation.filter(|&elevation| elevation >= mask) else {
            continue;
        };
        let slipped = this.frequencies.iter().enumerate();
        for (frequency, _) in slipped.filter(|(_, status)| status.slip & 1 != 0) {
            let harmless = |kind: ResidualKind| {
                rtk.double_differences()
                    .iter()
                    .filter(|row| {
                        row.kind == kind
                            && row.frequency == frequency
                            && group(row.satellite.system()) == group(satellite.system())
                    })
                    .flat_map(|row| [row.reference, row.satellite])
                    .filter_map(view)
                    .filter(|other| {
                        other
                            .frequencies
                            .get(frequency)
                            .is_some_and(|status| status.slip & 1 == 0)
                    })
                    .any(|other| {
                        other.satellite < satellite
                            || other
                                .elevation
                                .is_some_and(|value| value >= elevation + ELEVATION_MARGIN)
                    })
            };
            if !(harmless(ResidualKind::Phase) && harmless(ResidualKind::Code)) {
                return true;
            }
        }
    }
    false
}

/// One epoch of the post-processing of a local run.
struct PostEpoch {
    result: Result<Solution, Error>,
    base: Option<Time>,
    reached: bool,
}

fn post_process(run: &LocalRun) -> Vec<PostEpoch> {
    let input = PostInput::relative(&run.rover, &run.base, run.position, &run.nav);
    let options = PostOptions::relative(run.options.clone());
    let mut epochs = Vec::new();
    let done = process(&input, &options, &mut |step| {
        let reached = match (step.rtk, step.base, run.rover.get(step.index)) {
            (Some(rtk), Some(base), Some(rover)) => difference_can_reach(rtk, rover, base),
            _ => false,
        };
        epochs.push(PostEpoch {
            result: step.solution.cloned().map_err(Clone::clone),
            base: step.base.map(|base| base.time),
            reached,
        });
        ControlFlow::Continue(())
    });
    assert!(done.is_ok(), "the post-processing runs");
    epochs
}

/// Whether a solution is its line of the `.pos` file within the bounds of the stored runs.
fn within(solution: &Solution, line: &PosLine) -> bool {
    let d = compare_pos_line(solution, line);
    d.same_week
        && d.time <= TIME_BOUND
        && d.position.iter().all(|value| *value <= POSITION_BOUND)
        && d.same_q
        && d.same_satellites
        && d.deviations.iter().all(|value| *value <= DEVIATION_BOUND)
        && solution
            .age
            .is_some_and(|age| format!("{age:.2}") == format!("{:.2}", line.age))
        && (solution.ratio.unwrap_or(0.0) - line.ratio).abs() <= RTK_RATIO_BOUND
}

/// L1: the engine against the `.pos` files of the four runs.
fn check_engine(set: &LocalSet) -> Checked {
    let record = set.record_rtk();
    for (name, id, gps, late) in LOCAL_RUNS {
        let run = read_local_run(set, gps, late);
        let path = set.file(&rtk_reference_relative(
            set.name(),
            &format!("{name}_stable.pos"),
        ));
        let text = std::fs::read_to_string(path);
        assert!(text.is_ok(), "L1 the .pos file can be read");
        let lines = gpst_lines(&text.unwrap_or_default());
        assert!(
            lines.len() as u64 == rtk_run_lines(record.count(id)),
            "L1 the number of lines is that of the record"
        );
        let epochs = post_process(&run);
        let first = epochs.iter().position(|epoch| epoch.reached);
        let first = first.unwrap_or(epochs.len());
        // A line without a solution is before the difference when it is earlier than half
        // a second before that epoch.
        let limit = run.rover.get(first).map(|rover| rover.time + -0.5);
        let mut has_line = vec![false; epochs.len()];
        let (mut before, mut after_within, mut after_outside) = (0, 0, 0);
        for line in &lines {
            let found = epochs.iter().enumerate().find_map(|(index, epoch)| {
                let solution = epoch.result.as_ref().ok()?;
                let d = compare_pos_line(solution, line);
                (d.same_week && d.time <= TIME_BOUND).then_some((index, solution))
            });
            let early = match found {
                Some((index, _)) => index < first,
                None => limit.is_none_or(|limit| {
                    let (week, tow) = limit.to_gps_week();
                    (line.week, line.tow) < (week, tow)
                }),
            };
            let good = found.is_some_and(|(_, solution)| within(solution, line));
            if let Some(flag) = found.and_then(|(index, _)| has_line.get_mut(index)) {
                *flag = true;
            }
            if early {
                assert!(good, "L1 a line before the difference");
                before += 1;
            } else if good {
                after_within += 1;
            } else {
                after_outside += 1;
            }
        }
        let all_written = epochs
            .iter()
            .zip(&has_line)
            .take(first)
            .all(|(epoch, has_line)| epoch.result.is_err() || *has_line);
        assert!(
            all_written,
            "L1 a solution without a line before the difference"
        );
        println!(
            "L1 {name}: first epoch of a difference {first}, lines before {before}, within \
             after {after_within}, outside after {after_outside}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "local data"]
fn local_rtk_engine() {
    run_rtk_sets(&common::local_testdata_dir(), check_engine);
}

/// L2: the session on the epochs of the files gives the results of the post-processing in
/// all bits, with the same base epoch for each rover epoch.
fn check_session_replay(set: &LocalSet) -> Checked {
    for (name, _, gps, late) in LOCAL_RUNS {
        let run = read_local_run(set, gps, late);
        let mut options = RtkSessionOptions::default();
        options.rtk = run.options.clone();
        let session = RtkSession::new(options);
        assert!(session.is_ok(), "L2 the options are valid");
        let Ok(mut session) = session else {
            panic!("options");
        };
        // `push_navigation` gives the Klobuchar values of GPS and the Kepler and GLONASS
        // records; it gives no SBAS record.
        push_navigation(&mut session, &run.nav);
        push_station(&mut session, run.position);
        let steps = replay(&mut session, &run.rover, &run.base);
        assert!(session.stopped().is_none(), "L2 the session did not stop");
        let epochs = post_process(&run);
        assert!(steps.len() == epochs.len(), "L2 the number of epochs");
        for (step, epoch) in steps.iter().zip(&epochs) {
            assert!(step.base == epoch.base, "L2 the base epoch");
            assert!(bits(&step.result) == bits(&epoch.result), "L2 the result");
        }
        assert!(!steps.is_empty(), "L2 there are epochs");
        println!("L2 {name}: {} epochs equal", steps.len());
    }
    Ok(())
}

#[test]
#[ignore = "local data"]
fn local_rtk_session_replay() {
    run_rtk_sets(&common::local_testdata_dir(), check_session_replay);
}

/// The calendar form of a time gives the same line as week and time of week (made-up
/// line; 2025-11-27 09:00:00 GPST is week 2394, time of week 378000 s).
#[test]
fn pos_lines_with_a_calendar_time_are_read() {
    let rest = "50.0 20.0 100.0 2 9 1.0 1.0 2.0 0.1 0.1 0.1 0.00 0.0";
    let lines = gpst_lines(&format!("% head\n2025/11/27 09:00:00.000 {rest}\n"));
    assert!(lines == gpst_lines(&format!("2394 378000.000 {rest}\n")));
    assert_eq!(lines.len(), 1);
}

/// The frames of the raw logs of a local RTK set, and the time of the first rover epoch.
struct RawLogs {
    rover: Vec<Frame>,
    base: Vec<Rtcm3Frame>,
    first_time: Time,
}

fn read_raw_logs(set: &LocalSet) -> RawLogs {
    let read = |relative: String| {
        let bytes = std::fs::read(set.file(&relative));
        assert!(bytes.is_ok(), "a raw log can be read");
        bytes.unwrap_or_default()
    };
    let mut reader = FrameReader::new();
    reader.push(&read(rtk_ubx_relative(set.number())));
    let rover: Vec<Frame> = std::iter::from_fn(|| reader.next_frame()).collect();
    let mut reader = Rtcm3Reader::new();
    reader.push(&read(rtk_rtcm_relative(set.number())));
    let base = std::iter::from_fn(|| reader.next_frame()).collect();
    let first_time = rover_epochs(&rover).first().map(|epoch| epoch.time);
    assert!(first_time.is_some(), "the rover log has an epoch");
    let Some(first_time) = first_time else {
        panic!("no epoch");
    };
    RawLogs {
        rover,
        base,
        first_time,
    }
}

/// The epochs of the rover frames.
fn rover_epochs(frames: &[Frame]) -> Vec<ObsEpoch> {
    let mut decoder = UbxDecoder::new();
    let mut events = Vec::new();
    for frame in frames {
        decoder.push_frame(frame, &mut events);
    }
    events
        .into_iter()
        .filter_map(|event| match event {
            RawEvent::Epoch(epoch) => Some(epoch),
            _ => None,
        })
        .collect()
}

/// The base frames, cut after each frame that completes an epoch with records, each cut
/// with that epoch. Frames after the last epoch are left out.
fn base_groups(frames: &[Rtcm3Frame], time: Time) -> Vec<(ObsEpoch, Vec<Rtcm3Frame>)> {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(time);
    let mut groups = Vec::new();
    let mut group = Vec::new();
    for frame in frames {
        group.push(frame.clone());
        if let Ok(Rtcm3Output::Epoch(epoch)) = decoder.decode_frame(frame)
            && !epoch.satellites.is_empty()
        {
            groups.push((epoch, std::mem::take(&mut group)));
        }
    }
    groups
}

/// The message numbers of observations (legacy and MSM).
fn is_observation(number: u16) -> bool {
    matches!(number, 1001..=1004 | 1009..=1012 | 1071..=1137)
}

/// Whether the epoch is at an even second of its week.
fn is_even_second(time: Time) -> bool {
    time.to_gps_week().1.round() % 2.0 == 0.0
}

/// One frame of the input, in the order in which it is pushed.
enum Item {
    Rover(Frame),
    Base(Rtcm3Frame),
}

/// The order of the frames: before the frames of a rover epoch, the frames of the base
/// epochs that are at most `margin` after it. With `even` the observation messages of the
/// base epochs at odd seconds are dropped.
fn interleave(logs: &RawLogs, margin: f64, even: bool) -> Vec<Item> {
    let mut decoder = UbxDecoder::new();
    let mut base = base_groups(&logs.base, logs.first_time)
        .into_iter()
        .peekable();
    let mut items = Vec::new();
    let mut held = Vec::new();
    for frame in &logs.rover {
        let mut events = Vec::new();
        decoder.push_frame(frame, &mut events);
        held.push(frame.clone());
        let epoch = events.iter().find_map(|event| match event {
            RawEvent::Epoch(epoch) => Some(epoch.time),
            _ => None,
        });
        let Some(time) = epoch else {
            continue;
        };
        while let Some((epoch, frames)) = base.next_if(|(epoch, _)| epoch.time - time <= margin) {
            let drop = even && !is_even_second(epoch.time);
            let kept = frames
                .into_iter()
                .filter(|frame| !(drop && is_observation(frame.number())));
            items.extend(kept.map(Item::Base));
        }
        items.extend(held.drain(..).map(Item::Rover));
    }
    items
}

/// Puts one navigation result into the navigation data of the oracle.
fn oracle_navigation(nav: &mut Navigation, sbas: &mut SbasNav, event: NavEvent) {
    match event {
        NavEvent::Ephemeris(record) => nav.insert(record),
        NavEvent::GlonassEphemeris(record) => nav.insert_glonass(record),
        NavEvent::Klobuchar(klobuchar) => {
            let mut new = Navigation::new(nav.ephemerides().to_vec(), Some(klobuchar));
            for record in nav.glonass_ephemerides() {
                new.insert_glonass(record.clone());
            }
            new.replace_sbas(nav.sbas_ephemerides().to_vec());
            new.set_qzss_klobuchar(nav.qzss_klobuchar().copied());
            *nav = new;
        }
        NavEvent::QzssKlobuchar(klobuchar) => nav.set_qzss_klobuchar(Some(klobuchar)),
        NavEvent::SbasMessage(message) if sbas.push(&message).is_some() => {
            nav.replace_sbas(sbas.records().cloned().collect());
        }
        _ => {}
    }
}

/// The result of one rover epoch and the time of the base epoch that was used.
type Solved = (Result<Solution, Error>, Option<Time>);

/// The results of the engine for the input, with its own decoders and navigation data;
/// the base epoch of a rover epoch follows from the times.
fn engine_on_items(items: &[Item], time: Time, margin: f64, options: &RtkOptions) -> Vec<Solved> {
    let mut rover_decoder = UbxDecoder::new();
    let mut base_decoder = Rtcm3Decoder::new();
    base_decoder.set_time(time);
    let mut nav = Navigation::new(Vec::new(), None);
    let mut sbas = SbasNav::new();
    let mut bases: Vec<ObsEpoch> = Vec::new();
    let mut position = EcefPosition::from_raw([0.0; 3]);
    let engine = Rtk::new(options.clone());
    assert!(engine.is_ok(), "the options are valid");
    let Ok(mut engine) = engine else {
        panic!("options");
    };
    let mut results = Vec::new();
    for item in items {
        match item {
            Item::Rover(frame) => {
                let mut events = Vec::new();
                rover_decoder.push_frame(frame, &mut events);
                for event in events {
                    match event {
                        RawEvent::Navigation(event) => {
                            oracle_navigation(&mut nav, &mut sbas, event);
                        }
                        RawEvent::Epoch(rover) => {
                            let pair = bases.iter().rfind(|base| base.time - rover.time <= margin);
                            let empty = ObsEpoch {
                                time: rover.time,
                                satellites: Vec::new(),
                                code_selection: None,
                            };
                            let base = pair.unwrap_or(&empty);
                            let result = engine.solve(&rover, base, &position, &nav);
                            results.push((result, pair.map(|base| base.time)));
                        }
                        _ => {}
                    }
                }
            }
            Item::Base(frame) => match base_decoder.decode_frame(frame) {
                Ok(Rtcm3Output::Epoch(epoch)) if !epoch.satellites.is_empty() => {
                    bases.push(epoch);
                }
                Ok(Rtcm3Output::Station(station)) => {
                    let squares = station.position.as_array().iter().map(|v| v * v);
                    if squares.sum::<f64>().sqrt() > RE_WGS84 / 2.0 {
                        position = station.position;
                    }
                }
                Ok(Rtcm3Output::Navigation(event)) => {
                    oracle_navigation(&mut nav, &mut sbas, event);
                }
                _ => {}
            },
        }
    }
    results
}

/// The results of the session for the bytes of the input.
fn session_on_items(items: &[Item], time: Time, options: &RtkOptions) -> Vec<Solved> {
    let mut session_options = RtkSessionOptions::default();
    session_options.rtk = options.clone();
    let session = RtkSession::new(session_options);
    assert!(session.is_ok(), "the options are valid");
    let Ok(mut session) = session else {
        panic!("options");
    };
    session.set_base_time(time);
    let mut events = Vec::new();
    for item in items {
        match item {
            Item::Rover(frame) => session.push_rover_bytes(&frame.to_bytes(), &mut events),
            Item::Base(frame) => session.push_base_bytes(&frame.to_bytes(), &mut events),
        }
    }
    assert!(session.stopped().is_none(), "the session did not stop");
    events
        .into_iter()
        .filter_map(|event| match event {
            RtkSessionEvent::Epoch { result, base, .. } => Some((result, base)),
            _ => None,
        })
        .collect()
}

/// L3: raw bytes in the order of the input, all base epochs or those of the even seconds,
/// with the order rule and with base epochs that are not after the rover epoch.
fn check_session_bytes(set: &LocalSet) -> Checked {
    let logs = read_raw_logs(set);
    let mut gps = RtkOptions::default();
    gps.systems = vec![System::Gps];
    let all = RtkOptions::default();
    let cases = [
        ("order, all base", ORDER_MARGIN, false, &all),
        ("order, even base", ORDER_MARGIN, true, &all),
        ("strict, all base", 0.0, false, &all),
        ("strict, even base", 0.0, true, &all),
        ("strict, all base, GPS", 0.0, false, &gps),
    ];
    for (name, margin, even, options) in cases {
        let items = interleave(&logs, margin, even);
        let expected = engine_on_items(&items, logs.first_time, margin, options);
        let results = session_on_items(&items, logs.first_time, options);
        assert!(!expected.is_empty(), "L3 there are epochs");
        assert!(results.len() == expected.len(), "L3 the number of epochs");
        for (found, wanted) in results.iter().zip(&expected) {
            assert!(found.1 == wanted.1, "L3 the base epoch");
            assert!(bits(&found.0) == bits(&wanted.0), "L3 the result");
        }
        let ages: Vec<f64> = results
            .iter()
            .filter_map(|(result, _)| result.as_ref().ok()?.age)
            .collect();
        let near_one = ages.iter().filter(|&&age| (0.9..=1.1).contains(&age));
        let near_one = near_one.count();
        if margin == 0.0 && !even {
            assert!(
                2 * near_one > ages.len(),
                "L3 most ages are those of the time order"
            );
        }
        println!(
            "L3 {name}: {} epochs equal, {} ages, {near_one} near 1 s",
            results.len(),
            ages.len()
        );
    }
    Ok(())
}

#[test]
#[ignore = "local data"]
fn local_rtk_session_bytes() {
    run_rtk_sets(&common::local_testdata_dir(), check_session_bytes);
}

/// The bound of the times of L4 (s): RINEX prints 7 decimals.
const RINEX_TIME_BOUND: f64 = 1e-7 + 1e-9;
/// The bound of a pseudorange (m) or a phase (cycles) of L4: RINEX prints 3 decimals.
const RINEX_VALUE_BOUND: f64 = 0.0005 + 1e-6;

/// How many values of frequency slots 0 and 1 of the RINEX epochs were compared with the
/// raw epochs, and how many of them differ by more than the print step or are missing.
/// The times are checked too.
fn compare_with_rinex(raw: &[ObsEpoch], rinex: &[ObsEpoch]) -> (usize, usize) {
    assert!(raw.len() == rinex.len(), "L4 the number of epochs");
    let (mut compared, mut above) = (0, 0);
    for (raw, rinex) in raw.iter().zip(rinex) {
        assert!(
            (raw.time - rinex.time).abs() <= RINEX_TIME_BOUND,
            "L4 the time of an epoch"
        );
        for record in &rinex.satellites {
            let system = record.satellite.system();
            let found = raw
                .satellites
                .iter()
                .find(|other| other.satellite == record.satellite);
            let signals = record
                .signals
                .iter()
                .filter(|signal| matches!(signal.code.frequency_index(system), Some(0 | 1)));
            for signal in signals {
                let other =
                    found.and_then(|record| record.signals.iter().find(|o| o.code == signal.code));
                let pairs = [
                    (signal.pseudorange, other.and_then(|o| o.pseudorange)),
                    (signal.phase, other.and_then(|o| o.phase)),
                ];
                for (wanted, value) in pairs {
                    let Some(wanted) = wanted else {
                        continue;
                    };
                    compared += 1;
                    let near = value.is_some_and(|v| (v - wanted).abs() <= RINEX_VALUE_BOUND);
                    above += usize::from(!near);
                }
            }
        }
    }
    (compared, above)
}

/// L4: the epochs of the decoders against the RINEX files.
fn check_inputs(set: &LocalSet) -> Checked {
    let record = set.record_rtk();
    let counts = record.count("R01");
    let logs = read_raw_logs(set);
    let rover = rover_epochs(&logs.rover);
    let base: Vec<ObsEpoch> = base_groups(&logs.base, logs.first_time)
        .into_iter()
        .map(|(epoch, _)| epoch)
        .collect();
    let even: Vec<ObsEpoch> = base
        .iter()
        .filter(|epoch| is_even_second(epoch.time))
        .cloned()
        .collect();
    let inputs = [("rover", rover), ("base", base), ("base_2s", even)];
    for (index, (name, raw)) in inputs.into_iter().enumerate() {
        let file = set.file(&rtk_reference_relative(set.name(), &format!("{name}.obs")));
        let rinex = read_obs_file(file);
        assert!(rinex.is_ok(), "L4 an observation file can be read");
        let rinex = rinex.map(|rinex| rinex.epochs).unwrap_or_default();
        assert!(
            counts.get(index) == Some(&(rinex.len() as u64)),
            "L4 the number of epochs of the record"
        );
        let (compared, above) = compare_with_rinex(&raw, &rinex);
        println!("L4 {name}: {compared} values compared, {above} above the bound");
        assert!(compared > 0 && above == 0, "L4 no value above the bound");
    }
    Ok(())
}

#[test]
#[ignore = "local data"]
fn local_rtk_inputs() {
    run_rtk_sets(&common::local_testdata_dir(), check_inputs);
}
