//! Checks of the live RTK session (`rtklib2_stream::rtk_session`) against stored output of
//! the C program and against direct calls of the engine.
//!
//! * P1, P2: the session on the epochs of a stored run gives the lines of the C program
//!   (`testdata/reference/commands.txt`, the runs `move_default` and `gps_ar_default`).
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
use rtklib2_core::spp::{Solution, SolutionStatus};
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::RawEvent;
use rtklib2_formats::rtcm3::StationInfo;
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
