//! Behaviour of the live RTK session (`rtklib2_stream::rtk_session`).
//!
//! The data are the first epochs of the public pair of the stored run `move_default`
//! (`testdata/reference/commands.txt`), some of them cut or moved in time. Expected values
//! come from the rules of the module documentation of the session, or from direct calls of
//! the engine [`Rtk`] with the same input. Each assert message starts with the id of its
//! check; search the id in this file to find the check.

#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[path = "../../rtklib2-formats/tests/rtk_harness/mod.rs"]
mod rtk_harness;

use common::RTK_MOVE_RUN;
use rtk_harness::{RtkRun, read_obs_step, read_rtk_run};
use rtklib2_core::Error;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::rtk::{Rtk, RtkMode, RtkOptions};
use rtklib2_core::sat::System;
use rtklib2_core::spp::Solution;
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::RawEvent;
use rtklib2_formats::rtcm3::{Rtcm3Encoder, Rtcm3Frame, StationInfo};
use rtklib2_stream::rtk_session::{
    BasePosition, NavigationSource, RtkSession, RtkSessionEvent, RtkSessionOptions,
};

/// The exact text of a value: every digit of every number, and the sign of a zero.
fn bits<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

fn options(rtk: RtkOptions, base_position: BasePosition) -> RtkSessionOptions {
    let mut options = RtkSessionOptions::default();
    options.rtk = rtk;
    options.base_position = base_position;
    options
}

/// A session with the options of the engine `rtk` and the position of the run.
fn session(run: &RtkRun, rtk: RtkOptions) -> RtkSession {
    let fixed = BasePosition::Fixed(run.base_position);
    RtkSession::new(options(rtk, fixed)).expect("valid options")
}

/// All navigation data of the run, as rover events.
fn push_navigation(session: &mut RtkSession, run: &RtkRun) {
    let mut out = Vec::new();
    let klobuchar = run.nav.klobuchar().copied().map(NavEvent::Klobuchar);
    let records = run.nav.ephemerides().iter().cloned();
    let glonass = run.nav.glonass_ephemerides().iter().cloned();
    for event in klobuchar
        .into_iter()
        .chain(records.map(NavEvent::Ephemeris))
        .chain(glonass.map(NavEvent::GlonassEphemeris))
    {
        session.push_rover_event(RawEvent::Navigation(event), &mut out);
    }
    assert!(session.stopped().is_none(), "the public records fit");
}

type Outcome = Result<Solution, Error>;

/// The one epoch event of a rover epoch: the result and the time of the base epoch.
fn solve(session: &mut RtkSession, epoch: &ObsEpoch) -> (Outcome, Option<Time>) {
    let mut out = Vec::new();
    session.push_rover_event(RawEvent::Epoch(epoch.clone()), &mut out);
    match out.pop() {
        Some(RtkSessionEvent::Epoch { time, result, base }) if out.is_empty() => {
            assert_eq!(time, epoch.time, "the time of the rover epoch");
            (result, base)
        }
        other => panic!("not one epoch event: {other:?}"),
    }
}

fn empty(epoch: &ObsEpoch) -> ObsEpoch {
    ObsEpoch {
        time: epoch.time,
        satellites: Vec::new(),
        code_selection: None,
    }
}

/// S1 and S3: without base data each epoch says so, and with `output_single` the result is
/// that of the engine with an empty base epoch.
#[test]
fn no_base_data_gives_the_error_or_the_single_point_result() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut single = RtkOptions::default();
    single.output_single = true;
    for (id, rtk) in [("S1", RtkOptions::default()), ("S3", single)] {
        let mut session = session(&run, rtk.clone());
        push_navigation(&mut session, &run);
        let mut engine = Rtk::new(rtk.clone()).expect("valid options");
        for epoch in run.rover.iter().take(3) {
            let (result, base) = solve(&mut session, epoch);
            let expected = engine.solve(epoch, &empty(epoch), &run.base_position, &run.nav);
            assert_eq!(bits(&result), bits(&expected), "{id} engine");
            assert_eq!(base, None, "{id} no base time");
            if rtk.output_single {
                assert!(result.is_ok(), "{id} a single point solution");
            } else {
                assert_eq!(result, Err(Error::NoBaseObservations), "{id}");
            }
        }
    }
}

fn base_event(session: &mut RtkSession, event: RawEvent) -> Vec<RtkSessionEvent> {
    let mut out = Vec::new();
    session.push_base_event(event, &mut out);
    out
}

fn push_base(session: &mut RtkSession, epoch: &ObsEpoch) -> Vec<RtkSessionEvent> {
    base_event(session, RawEvent::Epoch(epoch.clone()))
}

fn station(position: [f64; 3], antenna_height: f64) -> StationInfo {
    let mut station = StationInfo::default();
    station.position = EcefPosition::from_raw(position);
    station.antenna_height = antenna_height;
    station
}

fn push_station(session: &mut RtkSession, station: &StationInfo) -> Vec<RtkSessionEvent> {
    base_event(session, RawEvent::Station(station.clone()))
}

/// The epoch at another time.
fn at(epoch: &ObsEpoch, time: Time) -> ObsEpoch {
    let mut epoch = epoch.clone();
    epoch.time = time;
    epoch
}

/// The frame of one MSM7 message with the records of one system of the epoch. Each
/// signal gets the slot of its frequency; a second signal of a slot is left out.
fn msm_frame(epoch: &ObsEpoch, system: System, number: u16) -> Rtcm3Frame {
    let mut epoch = epoch.clone();
    epoch
        .satellites
        .retain(|record| record.satellite.system() == system);
    for record in &mut epoch.satellites {
        let mut used = Vec::new();
        record.signals.retain_mut(|signal| {
            signal.source_slot = signal.code.frequency_index(system);
            let fresh = signal.source_slot.is_some() && !used.contains(&signal.source_slot);
            used.push(signal.source_slot);
            fresh
        });
    }
    assert!(!epoch.satellites.is_empty(), "a satellite of the system");
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch).expect("observations");
    encoder.encode(number, false).expect("frame")
}

fn base_frame(session: &mut RtkSession, frame: &Rtcm3Frame) -> Vec<RtkSessionEvent> {
    let mut out = Vec::new();
    session.push_base_frame(frame, &mut out);
    out
}

/// The time of the one base epoch of a list of events.
fn base_time(events: &[RtkSessionEvent]) -> Time {
    match events {
        [RtkSessionEvent::BaseEpoch { time, .. }] => *time,
        other => panic!("not one base epoch: {other:?}"),
    }
}

/// S2: a base epoch without a position gives the typed error; after a station message
/// the next epoch has a solution.
#[test]
fn the_position_of_the_base_comes_from_a_station_message() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session =
        RtkSession::new(options(RtkOptions::default(), BasePosition::Stream)).expect("options");
    push_navigation(&mut session, &run);
    push_base(&mut session, &run.base[0]);
    let (result, base) = solve(&mut session, &run.rover[0]);
    assert_eq!(result, Err(Error::BasePositionUnknown), "S2 no position");
    assert_eq!(base, Some(run.base[0].time), "S2 base time");
    let events = push_station(&mut session, &station(run.base_position.into_array(), 0.0));
    assert!(
        matches!(events[..], [RtkSessionEvent::BaseStation { .. }]),
        "S2 station event"
    );
    push_base(&mut session, &run.base[1]);
    let (result, _) = solve(&mut session, &run.rover[1]);
    assert!(result.is_ok(), "S2 solves");
}

/// S4 and S5 (known difference LD10): a rover epoch uses the last base epoch that was
/// pushed before it, never one that comes after it.
#[test]
fn the_base_epoch_is_the_last_one_before_the_rover_epoch() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session = session(&run, RtkOptions::default());
    push_navigation(&mut session, &run);
    let mut engine = Rtk::new(RtkOptions::default()).expect("options");
    push_base(&mut session, &run.base[0]);
    push_base(&mut session, &run.base[1]);
    let (result, base) = solve(&mut session, &run.rover[1]);
    assert_eq!(base, Some(run.base[1].time), "S4 the later epoch");
    let expected = engine.solve(&run.rover[1], &run.base[1], &run.base_position, &run.nav);
    assert_eq!(bits(&result), bits(&expected), "S4 engine");
    let (_, base) = solve(&mut session, &run.rover[2]);
    push_base(&mut session, &run.base[2]);
    assert_eq!(base, Some(run.base[1].time), "S5 not used before it came");
    let (_, base) = solve(&mut session, &run.rover[3]);
    assert_eq!(base, Some(run.base[2].time), "S5 used for the next epoch");
}

/// S6: the engine limits the age in both directions; a base epoch stays in use until
/// then.
#[test]
fn an_old_or_early_base_epoch_is_used_up_to_the_age_limit() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let rover = &run.rover[0];
    for age in [30.0, 60.0, -30.0, -60.0] {
        let mut session = session(&run, RtkOptions::default());
        push_navigation(&mut session, &run);
        let base = at(&run.base[0], rover.time + -age);
        push_base(&mut session, &base);
        let (result, _) = solve(&mut session, rover);
        let mut engine = Rtk::new(RtkOptions::default()).expect("options");
        let expected = engine.solve(rover, &base, &run.base_position, &run.nav);
        assert_eq!(bits(&result), bits(&expected), "S6 engine, age {age}");
        let too_old = matches!(result, Err(Error::AgeOfDifferential { .. }));
        assert_eq!(too_old, f64::abs(age) > 30.0, "S6 age {age}");
    }
}

/// S7: a base epoch without records changes nothing and gives no event.
#[test]
fn an_empty_base_epoch_does_not_replace_the_held_one() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session = session(&run, RtkOptions::default());
    push_base(&mut session, &run.base[0]);
    let events = push_base(&mut session, &empty(&run.base[1]));
    assert!(events.is_empty(), "S7 no event");
    assert_eq!(session.base_epoch(), Some(&run.base[0]), "S7 held epoch");
}

/// S8: a new station position holds from the next epoch, with the same engine.
#[test]
fn a_new_station_position_keeps_the_filter() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session =
        RtkSession::new(options(RtkOptions::default(), BasePosition::Stream)).expect("options");
    push_navigation(&mut session, &run);
    let mut engine = Rtk::new(RtkOptions::default()).expect("options");
    let first = run.base_position.into_array();
    let second = [first[0] + 1.0, first[1], first[2]];
    for index in 0..6 {
        let position = if index < 3 { first } else { second };
        push_station(&mut session, &station(position, 0.0));
        push_base(&mut session, &run.base[index]);
        let (result, _) = solve(&mut session, &run.rover[index]);
        let position = EcefPosition::from_raw(position);
        let base = &run.base[index];
        let expected = engine.solve(&run.rover[index], base, &position, &run.nav);
        assert_eq!(bits(&result), bits(&expected), "S8 epoch {index}");
    }
}

/// S9 and S10: a position that is not set keeps the old one, the antenna height is not
/// added, and a fixed position stays.
#[test]
fn only_a_station_position_far_from_the_centre_counts() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let good = run.base_position.into_array();
    let mut stream =
        RtkSession::new(options(RtkOptions::default(), BasePosition::Stream)).expect("options");
    push_station(&mut stream, &station(good, 1.5));
    assert_eq!(stream.base_position(), Some(run.base_position), "S9 height");
    for bad in [[0.0; 3], [1e6, 0.0, 0.0]] {
        let events = push_station(&mut stream, &station(bad, 0.0));
        assert_eq!(events.len(), 1, "S9 the station data changed");
        assert_eq!(stream.base_position(), Some(run.base_position), "S9 kept");
    }
    let fixed_position = EcefPosition::from_raw([good[0] + 2.0, good[1], good[2]]);
    let fixed = BasePosition::Fixed(fixed_position);
    let mut fixed = RtkSession::new(options(RtkOptions::default(), fixed)).expect("options");
    let events = push_station(&mut fixed, &station(good, 0.0));
    assert!(
        matches!(events[..], [RtkSessionEvent::BaseStation { .. }]),
        "S10 station event"
    );
    assert_eq!(fixed.base_position(), Some(fixed_position), "S10 position");
}

/// S11: base ephemerides are used with `All` and dropped with `Rover`; the same record
/// from both sides is one record.
#[test]
fn the_navigation_source_decides_about_base_records() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let record = run.nav.ephemerides()[0].clone();
    let event = || RawEvent::Navigation(NavEvent::Ephemeris(record.clone()));
    let mut all = session(&run, RtkOptions::default());
    let events = base_event(&mut all, event());
    assert!(
        matches!(events[..], [RtkSessionEvent::Ephemeris { .. }]),
        "S11 event"
    );
    all.push_rover_event(event(), &mut Vec::new());
    assert_eq!(all.navigation().ephemerides().len(), 1, "S11 one record");
    for (source, solves) in [
        (NavigationSource::All, true),
        (NavigationSource::Rover, false),
    ] {
        let mut chosen = options(
            RtkOptions::default(),
            BasePosition::Fixed(run.base_position),
        );
        chosen.navigation = source;
        let mut session = RtkSession::new(chosen).expect("options");
        let records = run.nav.ephemerides().iter().cloned();
        let glonass = run.nav.glonass_ephemerides().iter().cloned();
        for event in records
            .map(NavEvent::Ephemeris)
            .chain(glonass.map(NavEvent::GlonassEphemeris))
        {
            base_event(&mut session, RawEvent::Navigation(event));
        }
        push_base(&mut session, &run.base[0]);
        let (result, _) = solve(&mut session, &run.rover[0]);
        assert_eq!(result.is_ok(), solves, "S11 {source:?}");
        let empty = session.navigation().ephemerides().is_empty();
        assert_eq!(empty, !solves, "S11 store {source:?}");
    }
}

/// S12 (known difference LD11): a base observation before any time is counted; a rover
/// epoch or the caller gives the time.
#[test]
fn base_observations_need_a_time() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let frame = msm_frame(&run.base[0], System::Gps, 1077);
    let mut by_rover = session(&run, RtkOptions::default());
    assert!(base_frame(&mut by_rover, &frame).is_empty(), "S12 no epoch");
    assert_eq!(by_rover.stats().base_without_time, 1, "S12 counted");
    assert_eq!(by_rover.stats().base_bad_messages, 0, "S12 not bad");
    let _ = solve(&mut by_rover, &run.rover[0]);
    let time = base_time(&base_frame(&mut by_rover, &frame));
    assert!((time - run.base[0].time).abs() < 1e-3, "S12 after a rover");
    let mut by_caller = session(&run, RtkOptions::default());
    by_caller.set_base_time(run.rover[0].time);
    let time = base_time(&base_frame(&mut by_caller, &frame));
    assert!((time - run.base[0].time).abs() < 1e-3, "S12 set by caller");
}

/// S13: the base time of the last second of a week, with the rover in the next week.
#[test]
fn a_week_end_between_base_and_rover_keeps_the_age() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let week = run.rover[0].time.to_gps_week().0;
    let before = Time::from_gps_week(week, 604_799.0).expect("time");
    let after = Time::from_gps_week(week + 1, 0.0).expect("time");
    let frame = msm_frame(&at(&run.base[0], before), System::Gps, 1077);
    let mut session = session(&run, RtkOptions::default());
    let _ = solve(&mut session, &at(&run.rover[0], after));
    assert_eq!(base_time(&base_frame(&mut session, &frame)), before, "S13");
    let (_, base) = solve(&mut session, &at(&run.rover[0], after));
    assert_eq!(base.map(|base| after - base), Some(1.0), "S13 age");
}

/// S14: a first rover time that is 10 weeks too early does not spoil the later base
/// times.
#[test]
fn a_wrong_first_rover_time_heals() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let right = run.rover[0].time;
    let early = right + -10.0 * 604_800.0;
    let frame = msm_frame(&run.base[0], System::Gps, 1077);
    let mut session = session(&run, RtkOptions::default());
    let _ = solve(&mut session, &at(&run.rover[0], early));
    let wrong = base_time(&base_frame(&mut session, &frame));
    assert!((wrong - run.base[0].time).abs() > 604_800.0, "S14 premise");
    let _ = solve(&mut session, &run.rover[0]);
    let time = base_time(&base_frame(&mut session, &frame));
    assert!((time - run.base[0].time).abs() < 1e-3, "S14 right again");
}

/// S15: a GLONASS message one second before the end of its day (21:00 UTC), with the
/// rover one second after it.
#[test]
fn a_glonass_message_gets_the_right_day() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let (week, tow) = run.rover[0].time.to_gps_week();
    // 21:00:00 UTC is 21:00:18 GPST at the date of the data.
    let day_end = tow - tow % 86_400.0 + 21.0 * 3_600.0 + 18.0;
    let before = Time::from_gps_week(week, day_end - 1.0).expect("time");
    let after = Time::from_gps_week(week, day_end + 1.0).expect("time");
    let glonass = read_obs_step("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx", None);
    let frame = msm_frame(&at(&glonass.epochs[0], before), System::Glonass, 1087);
    let mut session = session(&run, RtkOptions::default());
    let _ = solve(&mut session, &at(&run.rover[0], after));
    assert_eq!(base_time(&base_frame(&mut session, &frame)), before, "S15");
}

/// S19: every mode gives the results of the engine with the same epochs.
#[test]
fn every_mode_gives_the_results_of_the_engine() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    for mode in [
        RtkMode::Kinematic,
        RtkMode::Static,
        RtkMode::StaticStart,
        RtkMode::Dgps,
        RtkMode::Fixed,
    ] {
        let mut rtk = RtkOptions::default();
        rtk.mode = mode;
        rtk.rover_position = Some(run.base_position);
        let mut session = session(&run, rtk.clone());
        push_navigation(&mut session, &run);
        let mut engine = Rtk::new(rtk).expect("options");
        for index in 0..5 {
            push_base(&mut session, &run.base[index]);
            let (result, _) = solve(&mut session, &run.rover[index]);
            let (rover, base) = (&run.rover[index], &run.base[index]);
            let expected = engine.solve(rover, base, &run.base_position, &run.nav);
            assert_eq!(bits(&result), bits(&expected), "S19 {mode:?} {index}");
        }
    }
}

/// S19: the mode `Fixed` needs the position of the rover already at the start.
#[test]
fn a_fixed_rover_without_position_is_refused() {
    let mut rtk = RtkOptions::default();
    rtk.mode = RtkMode::Fixed;
    let built = RtkSession::new(options(rtk, BasePosition::Stream));
    assert_eq!(
        built.err(),
        Some(Error::RoverPositionUnknown),
        "S19 no rover position"
    );
}
