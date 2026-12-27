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
use proptest::prelude::*;
use rtk_harness::{RtkRun, read_obs_step, read_rtk_run};
use rtklib2_core::Error;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::Ephemeris;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::rtk::{Rtk, RtkMode, RtkOptions};
use rtklib2_core::sat::System;
use rtklib2_core::spp::Solution;
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::RawEvent;
use rtklib2_formats::rtcm3::{Rtcm3Encoder, Rtcm3Frame, StationInfo};
use rtklib2_formats::ubx::Frame;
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
    next_msm_frame(&mut Rtcm3Encoder::new(), epoch, system, number)
}

/// The same frame from an encoder that the caller keeps: its lock times grow from frame to
/// frame.
fn next_msm_frame(
    encoder: &mut Rtcm3Encoder,
    epoch: &ObsEpoch,
    system: System,
    number: u16,
) -> Rtcm3Frame {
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
    encoder.set_observations(epoch).expect("observations");
    encoder.encode(number, false).expect("frame")
}

/// The first GPS record of the run and its message 1019.
fn gps_ephemeris(run: &RtkRun) -> (Ephemeris, Rtcm3Frame) {
    let record = run
        .nav
        .ephemerides()
        .iter()
        .find(|record| record.satellite.system() == System::Gps)
        .expect("a GPS record");
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_ephemeris(record.clone());
    let frame = encoder.encode(1019, false).expect("1019");
    (record.clone(), frame)
}

/// Whether the store of the session holds a record of the satellite with this `toe`.
fn holds(session: &RtkSession, record: &Ephemeris) -> bool {
    let held = session.navigation().ephemerides();
    held.iter()
        .any(|held| held.satellite == record.satellite && held.toe == record.toe)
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
/// pushed before it; an epoch that comes later is used for the next rover epoch.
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
    let _ = solve(&mut session, &run.rover[2]);
    push_base(&mut session, &run.base[2]);
    let (_, base) = solve(&mut session, &run.rover[3]);
    assert_eq!(base, Some(run.base[2].time), "S5 used for the next epoch");
}

/// S6: the engine limits the age in both directions; a base epoch stays in use until
/// then. The epochs are real ones, 30 and 60 s apart.
#[test]
fn an_old_or_early_base_epoch_is_used_up_to_the_age_limit() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    for (rover, base, age) in [(30, 0, 30.0), (60, 0, 60.0), (0, 30, -30.0), (0, 60, -60.0)] {
        let (rover, base) = (&run.rover[rover], &run.base[base]);
        let mut session = session(&run, RtkOptions::default());
        push_navigation(&mut session, &run);
        push_base(&mut session, base);
        let (result, _) = solve(&mut session, rover);
        let mut engine = Rtk::new(RtkOptions::default()).expect("options");
        let expected = engine.solve(rover, base, &run.base_position, &run.nav);
        assert_eq!(bits(&result), bits(&expected), "S6 engine, age {age}");
        if f64::abs(age) > 30.0 {
            let too_old = matches!(result, Err(Error::AgeOfDifferential { .. }));
            assert!(too_old, "S6 age {age}");
        } else {
            let found = result.expect("S6 a solution at the limit").age;
            assert_eq!(found, Some(age), "S6 age {age}");
        }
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
/// times. A repeated ephemeris message with the same IODE is decoded again.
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
    let (record, ephemeris) = gps_ephemeris(&run);
    assert_eq!(base_frame(&mut session, &ephemeris).len(), 1, "S14 stored");
    assert!(!holds(&session, &record), "S14 premise: a wrong week");
    let _ = solve(&mut session, &run.rover[0]);
    let events = base_frame(&mut session, &ephemeris);
    assert!(
        matches!(events[..], [RtkSessionEvent::Ephemeris { .. }]),
        "S14 decoded again"
    );
    assert!(holds(&session, &record), "S14 the right week");
    let time = base_time(&base_frame(&mut session, &frame));
    assert!((time - run.base[0].time).abs() < 1e-3, "S14 right again");
}

/// S14: the same holds for a time that the caller replaces.
#[test]
fn a_new_base_time_of_the_caller_decodes_records_again() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let (record, ephemeris) = gps_ephemeris(&run);
    let mut session = session(&run, RtkOptions::default());
    session.set_base_time(run.rover[0].time + -10.0 * 604_800.0);
    assert_eq!(base_frame(&mut session, &ephemeris).len(), 1, "S14 stored");
    session.set_base_time(run.rover[0].time);
    assert_eq!(base_frame(&mut session, &ephemeris).len(), 1, "S14 again");
    assert!(holds(&session, &record), "S14 caller time");
}

/// S23: a base record that the navigation store cannot take is counted and does not stop
/// the session. Message 1019 with a satellite field of 40 to 63 gives such a record, of an
/// SBAS satellite; a decoded event can also hold a value that is not finite.
#[test]
fn a_base_record_that_the_store_cannot_take_is_counted() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let (record, ephemeris) = gps_ephemeris(&run);
    let mut session = session(&run, RtkOptions::default());
    session.set_base_time(run.rover[0].time);
    for field in [40_u8, 63] {
        // The satellite field is the 6 bits after the 12 bits of the message number.
        let mut payload = ephemeris.payload().to_vec();
        payload[1] = (payload[1] & 0xf0) | (field >> 2);
        payload[2] = (payload[2] & 0x3f) | (field << 6);
        let frame = Rtcm3Frame::from_payload(&payload).expect("a frame");
        assert!(base_frame(&mut session, &frame).is_empty(), "S23 {field}");
    }
    let mut broken = record;
    broken.f0 = f64::NAN;
    let event = RawEvent::Navigation(NavEvent::Ephemeris(broken));
    assert!(base_event(&mut session, event).is_empty(), "S23 not finite");
    let mut klobuchar = *run.nav.klobuchar().expect("values of GPS");
    klobuchar.alpha[0] = f64::INFINITY;
    let event = RawEvent::Navigation(NavEvent::Klobuchar(klobuchar));
    assert!(base_event(&mut session, event).is_empty(), "S23 Klobuchar");
    assert_eq!(session.stopped(), None, "S23 not stopped");
    assert_eq!(session.stats().base_bad_messages, 4, "S23 counted");
    assert!(session.navigation().ephemerides().is_empty(), "S23 store");
    let events = base_frame(&mut session, &ephemeris);
    assert!(
        matches!(events[..], [RtkSessionEvent::Ephemeris { .. }]),
        "S23 a good record after them"
    );
}

/// S24: after a change of the navigation source from `Rover` to `All`, a repeated base
/// record with the same IODE is used. The base epoch and the station stay.
#[test]
fn base_records_are_decoded_again_when_the_source_takes_them() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let (record, ephemeris) = gps_ephemeris(&run);
    let mut chosen = options(RtkOptions::default(), BasePosition::Stream);
    chosen.navigation = NavigationSource::Rover;
    let mut session = RtkSession::new(chosen.clone()).expect("options");
    session.set_base_time(run.rover[0].time);
    let station = station(run.base_position.into_array(), 0.0);
    push_station(&mut session, &station);
    push_base(&mut session, &run.base[0]);
    assert!(
        base_frame(&mut session, &ephemeris).is_empty(),
        "S24 dropped"
    );
    chosen.navigation = NavigationSource::All;
    session.set_options(chosen).expect("options");
    let events = base_frame(&mut session, &ephemeris);
    assert!(
        matches!(events[..], [RtkSessionEvent::Ephemeris { .. }]),
        "S24 decoded again"
    );
    assert!(holds(&session, &record), "S24 stored");
    assert_eq!(session.base_epoch(), Some(&run.base[0]), "S24 epoch stays");
    assert_eq!(session.base_station(), Some(&station), "S24 station stays");
    assert_eq!(session.base_position(), Some(run.base_position), "S24");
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

/// S16: new options start a new filter and keep the data; options that the engine
/// refuses change nothing.
#[test]
fn set_options_starts_a_new_filter() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session = session(&run, RtkOptions::default());
    push_navigation(&mut session, &run);
    for index in 0..3 {
        push_base(&mut session, &run.base[index]);
        let _ = solve(&mut session, &run.rover[index]);
    }
    let mut refused = session.options().clone();
    refused.rtk.frequencies = 0;
    let mut copy = session.clone();
    assert!(session.set_options(refused).is_err(), "S16 refused");
    let (kept, _) = solve(&mut session, &run.rover[3]);
    let (copied, _) = solve(&mut copy, &run.rover[3]);
    assert_eq!(bits(&kept), bits(&copied), "S16 unchanged");
    let held = station(run.base_position.into_array(), 1.0);
    push_station(&mut session, &held);
    let frame = msm_frame(&run.base[3], System::Gps, 1077).to_bytes();
    let (first, second) = frame.split_at(frame.len() / 2);
    let mut out = Vec::new();
    session.push_base_bytes(&frame, &mut out);
    let short = Rtcm3Frame::from_payload(&[0x3e, 0xd0]).expect("a frame");
    assert!(base_frame(&mut session, &short).is_empty(), "S16 bad");
    session.push_base_bytes(first, &mut out);
    push_base(&mut session, &run.base[2]);
    let stats = session.stats();
    assert_eq!(stats.base_bad_messages, 1, "S16 premise");
    let same = session.options().clone();
    session.set_options(same).expect("the same options");
    assert_eq!(session.base_epoch(), Some(&run.base[2]), "S16 base stays");
    assert_eq!(session.base_station(), Some(&held), "S16 station stays");
    assert_eq!(session.stats(), stats, "S16 counters stay");
    let (result, _) = solve(&mut session, &run.rover[4]);
    let mut engine = Rtk::new(RtkOptions::default()).expect("options");
    let expected = engine.solve(&run.rover[4], &run.base[2], &run.base_position, &run.nav);
    assert_eq!(bits(&result), bits(&expected), "S16 new engine");
    let mut out = Vec::new();
    session.push_base_bytes(second, &mut out);
    let time = base_time(&out);
    assert!((time - run.base[3].time).abs() < 1e-3, "S16 bytes stay");
}

/// S17: `clear_base` leaves nothing of the old base and keeps the navigation data.
#[test]
fn clear_base_drops_all_of_the_base() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session =
        RtkSession::new(options(RtkOptions::default(), BasePosition::Stream)).expect("options");
    push_navigation(&mut session, &run);
    let frame = msm_frame(&run.base[0], System::Gps, 1077);
    assert!(base_frame(&mut session, &frame).is_empty(), "S17 no time");
    push_station(&mut session, &station(run.base_position.into_array(), 0.0));
    push_base(&mut session, &run.base[0]);
    let _ = solve(&mut session, &run.rover[0]);
    let bytes = frame.to_bytes();
    let short = Rtcm3Frame::from_payload(&[0x3e, 0xd0]).expect("a frame");
    session.push_base_bytes(&short.to_bytes(), &mut Vec::new());
    session.push_base_bytes(&bytes[..bytes.len() / 2], &mut Vec::new());
    let stats = session.stats();
    assert_eq!(
        (stats.base_without_time, stats.base_bad_messages),
        (1, 1),
        "S17 premise"
    );
    assert_eq!(stats.base_reader.frames, 1, "S17 premise: reader");
    session.clear_base();
    assert_eq!(session.base_epoch(), None, "S17 epoch");
    assert_eq!(session.base_station(), None, "S17 station");
    assert_eq!(session.base_position(), None, "S17 position");
    let stats = session.stats();
    assert_eq!(
        (stats.base_without_time, stats.base_bad_messages),
        (0, 0),
        "S17"
    );
    assert_eq!(stats.base_reader.frames, 0, "S17 reader");
    assert!(
        !session.navigation().ephemerides().is_empty(),
        "S17 navigation"
    );
    let mut out = Vec::new();
    session.push_base_bytes(&bytes, &mut out);
    assert!(
        (base_time(&out) - run.base[0].time).abs() < 1e-3,
        "S17 new bytes"
    );
    push_station(&mut session, &station(run.base_position.into_array(), 0.0));
    let (result, _) = solve(&mut session, &run.rover[1]);
    let mut engine = Rtk::new(RtkOptions::default()).expect("options");
    let base = session.base_epoch().expect("the new base epoch");
    let expected = engine.solve(&run.rover[1], base, &run.base_position, &run.nav);
    assert_eq!(bits(&result), bits(&expected), "S17 new engine");
}

/// S18: a full navigation store stops the session once; after that nothing changes.
#[test]
fn a_stopped_session_stays_stopped() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session = session(&run, RtkOptions::default());
    let record = run.nav.ephemerides()[0].clone();
    let (week, tow) = record.toe.to_gps_week();
    let mut events = Vec::new();
    for id in 0..65 {
        let mut future = record.clone();
        future.iode = id;
        future.toe = Time::from_gps_week(week + 1, tow + f64::from(id)).expect("time");
        future.toc = future.toe;
        future.ttr = Time::from_gps_week(week - 1, tow).expect("time");
        let event = RawEvent::Navigation(NavEvent::Ephemeris(future));
        session.push_rover_event(event, &mut events);
    }
    let stops = events
        .iter()
        .filter(|event| matches!(event, RtkSessionEvent::Stopped { .. }))
        .count();
    assert_eq!(stops, 1, "S18 one stop");
    assert!(session.stopped().is_some(), "S18 stopped");
    let stats = session.stats();
    let count = events.len();
    let records = session.navigation().ephemerides().len();
    let frame = msm_frame(&run.base[0], System::Gps, 1077);
    let ubx = empty_rawx_frame();
    let mut alive = RtkSession::new(RtkSessionOptions::default()).expect("options");
    let mut seen = Vec::new();
    alive.push_rover_frame(&ubx, &mut seen);
    assert!(
        !seen.is_empty(),
        "S18 premise: the rover frame gives events"
    );
    let station = station(run.base_position.into_array(), 0.0);
    let check = |session: &mut RtkSession, events: &mut Vec<RtkSessionEvent>| {
        session.push_rover_bytes(&ubx.to_bytes(), events);
        session.push_rover_frame(&ubx, events);
        session.push_rover_event(RawEvent::Epoch(run.rover[0].clone()), events);
        let nav = NavEvent::Ephemeris(run.nav.ephemerides()[1].clone());
        session.push_rover_event(RawEvent::Navigation(nav.clone()), events);
        session.push_base_bytes(&frame.to_bytes(), events);
        session.push_base_frame(&frame, events);
        session.push_base_event(RawEvent::Epoch(run.base[0].clone()), events);
        session.push_base_event(RawEvent::Station(station.clone()), events);
        session.push_base_event(RawEvent::Navigation(nav), events);
        assert_eq!(
            (events.len(), session.stats()),
            (count, stats),
            "S18 nothing"
        );
        assert_eq!(session.base_epoch(), None, "S18 no base epoch");
        assert_eq!(session.base_station(), None, "S18 no station");
        let held = session.navigation().ephemerides().len();
        assert_eq!(held, records, "S18 no record");
    };
    check(&mut session, &mut events);
    let same = session.options().clone();
    session.set_options(same).expect("options");
    session.clear_base();
    assert!(session.stopped().is_some(), "S18 still stopped");
    check(&mut session, &mut events);
}

/// S20: with `interpolate_base` and base epochs that are not after the rover epoch, the
/// results are those of the engine.
#[test]
fn base_interpolation_is_left_to_the_engine() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut rtk = RtkOptions::default();
    rtk.interpolate_base = true;
    let mut session = session(&run, rtk.clone());
    push_navigation(&mut session, &run);
    let mut engine = Rtk::new(rtk).expect("options");
    for index in 1..6 {
        push_base(&mut session, &run.base[index - 1]);
        let (result, _) = solve(&mut session, &run.rover[index]);
        let (rover, base) = (&run.rover[index], &run.base[index - 1]);
        let expected = engine.solve(rover, base, &run.base_position, &run.nav);
        assert_eq!(bits(&result), bits(&expected), "S20 epoch {index}");
    }
}

/// S21: a clone is independent, and a station event comes only when the data changed.
#[test]
fn a_clone_is_independent_and_the_same_station_gives_no_event() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session = session(&run, RtkOptions::default());
    let first = station(run.base_position.into_array(), 0.0);
    assert_eq!(push_station(&mut session, &first).len(), 1, "S21 new");
    assert!(push_station(&mut session, &first).is_empty(), "S21 same");
    let mut copy = session.clone();
    push_base(&mut copy, &run.base[0]);
    push_station(&mut copy, &station(run.base_position.into_array(), 2.0));
    assert_eq!(session.base_epoch(), None, "S21 epoch");
    assert_eq!(session.base_station(), Some(&first), "S21 station");
}

/// S25: after a base time that is replaced by one more than half a day from it, the filter
/// starts again with the first base epoch of the new decoder: that decoder cannot flag a
/// loss of lock that happened in between. A rover epoch or the caller replaces the time.
/// Until that base epoch the old one stays in use. The later data are those of the run, one
/// week later.
#[test]
fn a_long_gap_of_the_base_starts_a_new_filter() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let later = |epoch: &ObsEpoch| at(epoch, epoch.time + WEEK);
    for (id, by_caller) in [("S25 rover", false), ("S25 caller", true)] {
        let mut session = session(&run, RtkOptions::default());
        push_navigation(&mut session, &run);
        session.set_base_time(run.rover[0].time);
        let mut before = Rtcm3Encoder::new();
        for index in [0, 30] {
            let frame = next_msm_frame(&mut before, &run.base[index], System::Gps, 1077);
            base_time(&base_frame(&mut session, &frame));
        }
        let (result, _) = solve(&mut session, &run.rover[30]);
        assert!(result.is_ok(), "{id} premise: solved before the gap");
        push_navigation_a_week_later(&mut session, &run);
        if by_caller {
            session.set_base_time(run.rover[31].time + WEEK);
        } else {
            let (result, _) = solve(&mut session, &later(&run.rover[31]));
            let too_old = matches!(result, Err(Error::AgeOfDifferential { .. }));
            assert!(too_old, "{id} the gap epoch");
        }
        let mut engine = Rtk::new(RtkOptions::default()).expect("options");

        // The session does not get the first frame, so its first lock time is not zero.
        let mut after = Rtcm3Encoder::new();
        let _ = next_msm_frame(&mut after, &later(&run.base[31]), System::Gps, 1077);
        for index in 32..37 {
            let frame = next_msm_frame(&mut after, &later(&run.base[index]), System::Gps, 1077);
            base_time(&base_frame(&mut session, &frame));
            let base = session.base_epoch().expect("a base epoch").clone();
            if index == 32 {
                let signals = base.satellites.iter().flat_map(|sat| &sat.signals);
                assert!(
                    signals.into_iter().all(|signal| signal.lli & 1 == 0),
                    "{id} premise: no flag shows the loss of lock"
                );
            }
            let rover = later(&run.rover[index]);
            let (result, _) = solve(&mut session, &rover);
            let expected = engine.solve(&rover, &base, &run.base_position, session.navigation());
            assert_eq!(bits(&result), bits(&expected), "{id} epoch {index}");
            assert!(result.is_ok(), "{id} solved after the gap");
        }
    }
}

/// S26: a gap of the base of some minutes keeps the filter.
#[test]
fn a_gap_of_some_minutes_keeps_the_filter() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session = session(&run, RtkOptions::default());
    push_navigation(&mut session, &run);
    let mut engine = Rtk::new(RtkOptions::default()).expect("options");
    let mut fresh = Rtk::new(RtkOptions::default()).expect("options");
    let mut last = None;
    // The rover epoch 240 has only the old base epoch.
    for (rover, base) in [(1, 1), (2, 2), (3, 3), (240, 3), (241, 241)] {
        push_base(&mut session, &run.base[base]);
        session.set_base_time(run.base[base].time);
        let (result, _) = solve(&mut session, &run.rover[rover]);
        let (rover_epoch, base_epoch) = (&run.rover[rover], &run.base[base]);
        let expected = engine.solve(rover_epoch, base_epoch, &run.base_position, &run.nav);
        assert_eq!(bits(&result), bits(&expected), "S26 epoch {rover}");
        last = Some(result);
    }
    let new = fresh.solve(
        &run.rover[241],
        &run.base[241],
        &run.base_position,
        &run.nav,
    );
    assert_ne!(
        bits(&last.expect("a result")),
        bits(&new),
        "S26 premise: a new filter would give another result"
    );
}

/// The navigation data of the run, one week later, as rover events. GPS only: all records
/// twice would fill the store.
fn push_navigation_a_week_later(session: &mut RtkSession, run: &RtkRun) {
    let records = run.nav.ephemerides().iter();
    for record in records.filter(|record| record.satellite.system() == System::Gps) {
        let mut record = record.clone();
        record.toe = record.toe + WEEK;
        record.toc = record.toc + WEEK;
        record.ttr = record.ttr + WEEK;
        let event = RawEvent::Navigation(NavEvent::Ephemeris(record));
        session.push_rover_event(event, &mut Vec::new());
    }
}

const WEEK: f64 = 604_800.0;

/// S27: a base that comes as events only never starts the filter again, also when its
/// times span more than half a day: the base decoder of the session is not used.
#[test]
fn base_events_keep_the_filter_over_half_a_day() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut session = session(&run, RtkOptions::default());
    push_navigation(&mut session, &run);
    let mut engine = Rtk::new(RtkOptions::default()).expect("options");
    let mut fresh = Rtk::new(RtkOptions::default()).expect("options");
    let (mut last, mut new) = (None, None);
    for (index, shift) in [(1, 0.0), (2, 0.0), (3, 0.0), (4, WEEK), (5, WEEK)] {
        if index == 4 {
            push_navigation_a_week_later(&mut session, &run);
        }
        let rover = at(&run.rover[index], run.rover[index].time + shift);
        let base = at(&run.base[index], run.base[index].time + shift);
        push_base(&mut session, &base);
        let (result, _) = solve(&mut session, &rover);
        let expected = engine.solve(&rover, &base, &run.base_position, session.navigation());
        assert_eq!(bits(&result), bits(&expected), "S27 epoch {index}");
        if index < 4 {
            assert!(result.is_ok(), "S27 epoch {index} solves");
        }
        if index == 4 {
            let other = fresh.solve(&rover, &base, &run.base_position, session.navigation());
            (last, new) = (Some(bits(&result)), Some(bits(&other)));
        }
    }
    assert_ne!(
        last, new,
        "S27 premise: a new filter would give another result"
    );
}

/// What makes the session start a new base decoder in [`solve_after_a_new_decoder`].
#[derive(Clone, Copy, Debug)]
enum Restart {
    /// The navigation source changes from `Rover` to `All`.
    Source,
    /// The caller sets a time far away and then the right one.
    CallerTime,
    /// One rover epoch is more than half a day early.
    RoverTime,
}

/// The base frames of a new decoder carry a smaller lock time than those before and no
/// flag. Before the first of them, a solve with the held base epoch makes new phase
/// biases. From that first frame on the results are those of a new engine.
fn solve_after_a_new_decoder(restart: Restart) {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut chosen = options(
        RtkOptions::default(),
        BasePosition::Fixed(run.base_position),
    );
    if matches!(restart, Restart::Source) {
        chosen.navigation = NavigationSource::Rover;
    }
    let mut session = RtkSession::new(chosen.clone()).expect("options");
    push_navigation(&mut session, &run);
    session.set_base_time(run.rover[0].time);
    let mut before = Rtcm3Encoder::new();
    for index in [0, 30] {
        let frame = next_msm_frame(&mut before, &run.base[index], System::Gps, 1077);
        base_time(&base_frame(&mut session, &frame));
    }
    let (result, _) = solve(&mut session, &run.rover[30]);
    assert!(result.is_ok(), "{restart:?} premise: solved before");

    match restart {
        Restart::Source => {
            chosen.navigation = NavigationSource::All;
            session.set_options(chosen).expect("options");
        }
        Restart::CallerTime => {
            session.set_base_time(run.rover[30].time + WEEK);
            session.set_base_time(run.rover[30].time);
        }
        Restart::RoverTime => {
            let early = at(&run.rover[31], run.rover[31].time + -46_800.0);
            let _ = solve(&mut session, &early);
        }
    }
    // The first epoch after a time jump can give no solution; the second one solves.
    let _ = solve(&mut session, &run.rover[31]);
    // A base epoch of the caller is not one of the new decoder, and a clone is as new as
    // its session.
    let held = session.base_epoch().expect("the held epoch").clone();
    push_base(&mut session, &held);
    let (result, _) = solve(&mut session, &run.rover[31]);
    assert!(result.is_ok(), "{restart:?} premise: the held epoch solves");
    let mut session = session.clone();

    // The session does not get the first frame, so its first lock time is not zero.
    let mut after = Rtcm3Encoder::new();
    let _ = next_msm_frame(&mut after, &run.base[31], System::Gps, 1077);
    let mut engine = Rtk::new(RtkOptions::default()).expect("options");
    for index in 32..37 {
        let frame = next_msm_frame(&mut after, &run.base[index], System::Gps, 1077);
        base_time(&base_frame(&mut session, &frame));
        let base = session.base_epoch().expect("a base epoch").clone();
        let mut signals = base.satellites.iter().flat_map(|sat| &sat.signals);
        assert!(
            index > 32 || signals.all(|signal| signal.lli & 1 == 0),
            "{restart:?} premise: no flag shows the loss of lock"
        );
        let rover = &run.rover[index];
        let (result, _) = solve(&mut session, rover);
        let expected = engine.solve(rover, &base, &run.base_position, session.navigation());
        assert_eq!(bits(&result), bits(&expected), "{restart:?} epoch {index}");
        assert!(result.is_ok(), "{restart:?} epoch {index} solves");
    }
}

/// S28: a new base decoder because of a new navigation source.
#[test]
fn a_new_source_starts_a_new_filter_with_the_first_new_base_epoch() {
    solve_after_a_new_decoder(Restart::Source);
}

/// S29: a new base decoder because of a base time that the caller replaces twice. The two
/// decoders give one new filter.
#[test]
fn a_replaced_caller_time_starts_a_new_filter_with_the_first_new_base_epoch() {
    solve_after_a_new_decoder(Restart::CallerTime);
}

/// S30: a new base decoder because of one rover epoch that is far too early.
#[test]
fn a_wrong_rover_time_starts_a_new_filter_with_the_first_new_base_epoch() {
    solve_after_a_new_decoder(Restart::RoverTime);
}

/// An RXM-RAWX frame without measurements.
fn empty_rawx_frame() -> Frame {
    let mut payload = 1.0e3_f64.to_le_bytes().to_vec();
    payload.extend(2400_u16.to_le_bytes());
    payload.extend([0; 6]);
    Frame::new(0x02, 0x15, payload).expect("frame")
}

/// Bytes that no rule limits, with some whole frames between them: a station message of
/// the base and a measurement message of the rover without measurements.
fn input() -> impl Strategy<Value = Vec<u8>> {
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_station(station([1.0e6, 2.0e6, 6.0e6], 0.0));
    let base = encoder.encode(1006, false).expect("frame").to_bytes();
    let rover = empty_rawx_frame().to_bytes();
    let part = prop_oneof![
        proptest::collection::vec(any::<u8>(), 0..40),
        Just(base),
        Just(rover),
    ];
    proptest::collection::vec(part, 0..6).prop_map(|parts| parts.concat())
}

/// The events and the counters after the bytes, the base first, in pieces of `size`.
fn pushed(rover: &[u8], base: &[u8], size: usize) -> String {
    let options = RtkSessionOptions::default();
    let mut session = RtkSession::new(options).expect("options");
    let mut events = Vec::new();
    for piece in base.chunks(size) {
        session.push_base_bytes(piece, &mut events);
    }
    for piece in rover.chunks(size) {
        session.push_rover_bytes(piece, &mut events);
    }
    bits(&(events, session.stats()))
}

proptest! {
    /// S22: any bytes in any pieces give no panic and the events of one piece.
    #[test]
    fn pieces_of_any_bytes_give_the_same_events(
        rover in input(),
        base in input(),
        size in 1_usize..50,
    ) {
        prop_assert_eq!(pushed(&rover, &base, size), pushed(&rover, &base, usize::MAX), "S22");
    }
}

/// S19: every mode gives the results of the engine with the same epochs. The rover
/// position of the options is that of a kinematic solution of the first epoch, so the mode
/// `Fixed` solves too.
#[test]
fn every_mode_gives_the_results_of_the_engine() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let mut kinematic = Rtk::new(RtkOptions::default()).expect("options");
    let rover_position = kinematic
        .solve(&run.rover[0], &run.base[0], &run.base_position, &run.nav)
        .expect("a first solution")
        .position;
    for mode in [
        RtkMode::Kinematic,
        RtkMode::Static,
        RtkMode::StaticStart,
        RtkMode::Dgps,
        RtkMode::Fixed,
    ] {
        let mut rtk = RtkOptions::default();
        rtk.mode = mode;
        rtk.rover_position = Some(rover_position);
        let mut session = session(&run, rtk.clone());
        push_navigation(&mut session, &run);
        let mut engine = Rtk::new(rtk).expect("options");
        for index in 0..5 {
            push_base(&mut session, &run.base[index]);
            let (result, _) = solve(&mut session, &run.rover[index]);
            let (rover, base) = (&run.rover[index], &run.base[index]);
            let expected = engine.solve(rover, base, &run.base_position, &run.nav);
            assert_eq!(bits(&result), bits(&expected), "S19 {mode:?} {index}");
            assert!(result.is_ok(), "S19 {mode:?} {index} solves");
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
