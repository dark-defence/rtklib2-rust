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
use rtk_harness::{RtkRun, read_rtk_run};
use rtklib2_core::Error;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::rtk::{Rtk, RtkMode, RtkOptions};
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::RawEvent;
use rtklib2_stream::rtk_session::{BasePosition, RtkSession, RtkSessionEvent, RtkSessionOptions};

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

/// The one epoch event of a rover epoch: the result and the time of the base epoch.
fn solve(
    session: &mut RtkSession,
    epoch: &ObsEpoch,
) -> (
    Result<rtklib2_core::spp::Solution, Error>,
    Option<rtklib2_core::time::Time>,
) {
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
