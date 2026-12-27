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
//!
//! The inputs of the runs are RINEX files, so they go into the session as decoded events.
//! No test here says anything about accuracy. Each assert message starts with the id of
//! its check; search the id in this file to find the check.

#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[path = "../../rtklib2-formats/tests/rtk_harness/mod.rs"]
mod rtk_harness;

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, RTK_DEFAULT_RUN, RTK_MOVE_RUN, RTK_RATIO_BOUND,
    assert_pos_values, parse_pos_lines, read_rtk_run_file,
};
use rtk_harness::{check_whole_c_text, read_rtk_run};
use rtklib2_core::Error;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::rtk::{Rtk, RtkOptions};
use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;
use rtklib2_core::spp::{Solution, SolutionStatus};
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::RawEvent;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Encoder, Rtcm3Frame, Rtcm3Output, StationInfo};
use rtklib2_formats::ubx::Frame;
use rtklib2_formats::ubx::decoder::UbxDecoder;
use rtklib2_stream::rtk_session::{BasePosition, RtkSession, RtkSessionEvent, RtkSessionOptions};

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
    }
    assert!(solved > wanted / 2, "P5 solutions");
}
