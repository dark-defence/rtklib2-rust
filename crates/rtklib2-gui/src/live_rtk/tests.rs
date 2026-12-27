//! The data of these tests are the public values of a moving receiver as made-up u-blox
//! and RTCM 3 frames. Each assert message names no value of the data.

use rtklib2_formats::rtcm3::{Rtcm3Encoder, Rtcm3Frame};
use rtklib2_formats::ubx::Frame;

use super::*;
use crate::common::RTK_MOVE_RUN;
use crate::live_frames::{base_head, msm_frames, rawx_frame};
use crate::rtk_harness::read_rtk_run;

/// The frames of the public pair.
pub(crate) struct Pair {
    /// The station message and the ephemerides of the base.
    pub(crate) head: Vec<Rtcm3Frame>,
    /// For each epoch: the messages of the base and the frame of the rover.
    pub(crate) epochs: Vec<(Vec<Rtcm3Frame>, Frame)>,
}

/// The first `count` epochs of the pair. The base needs the time of the rover for its
/// observations and ephemerides, so the head comes again with the second epoch.
pub(crate) fn public_pair(count: usize) -> Pair {
    let run = read_rtk_run(RTK_MOVE_RUN);
    let head = base_head(&run.nav, run.base_position);
    let mut encoder = Rtcm3Encoder::new();
    let mut base = run.base.iter().peekable();
    let mut epochs = Vec::new();
    for (index, rover) in run.rover.iter().take(count).enumerate() {
        let mut frames = Vec::new();
        if index < 2 {
            frames.extend(head.iter().cloned());
        }
        while let Some(next) = base.next_if(|next| next.time - rover.time <= 0.025) {
            frames.extend(msm_frames(&mut encoder, next));
        }
        let lock = u16::try_from(1000 * (index + 1)).expect("a lock time");
        epochs.push((frames, rawx_frame(rover, lock)));
    }
    assert_eq!(epochs.len(), count);
    Pair { head, epochs }
}

/// An engine that had the first `count` epochs of the pair from connection 5, and its
/// events.
fn fed(pair: &Pair) -> (RtkEngine, Vec<SessionEvent>) {
    let mut engine = RtkEngine::new();
    let mut events = Vec::new();
    for (base, rover) in &pair.epochs {
        engine.push_base(5, base, &mut events);
        engine.push_rover(rover, &mut events);
    }
    (engine, events)
}

#[test]
fn the_options_are_the_defaults_of_the_library() {
    assert_eq!(rtk_options(), RtkSessionOptions::default());
}

#[test]
fn an_epoch_gives_the_age_and_the_distance_to_the_base() {
    let pair = public_pair(4);
    let (engine, events) = fed(&pair);
    let solutions = events
        .iter()
        .filter(|event| matches!(event, SessionEvent::Epoch { result: Ok(_), .. }));
    assert!(solutions.count() > 0);
    let facts = engine.facts();
    assert!(facts.position_known);
    assert!(facts.satellites.is_some_and(|count| count > 4));
    assert!(facts.age_s.is_some_and(|age| age.abs() < 0.05));
    assert!(facts.baseline_m.is_some_and(|m| m > 1.0));
    assert!(facts.without_time > 0, "the head before the first epoch");
    assert_eq!(facts.bad_messages, 0);
}

#[test]
fn a_later_connection_drops_the_base_and_keeps_the_orbits() {
    let pair = public_pair(4);
    let (mut engine, mut events) = fed(&pair);
    let records = engine.navigation().ephemerides().len();
    assert!(records > 0);
    let before = engine.facts();
    // No message, and a message of an earlier connection.
    engine.push_base(9, &[], &mut events);
    engine.push_base(4, &pair.head, &mut events);
    assert_eq!(engine.facts(), before);
    // The station message only: the epoch of the old base is gone.
    engine.push_base(6, &pair.head[..1], &mut events);
    let facts = engine.facts();
    assert!(facts.position_known);
    assert_eq!(
        (facts.satellites, facts.age_s, facts.baseline_m),
        (None, None, None)
    );
    assert_eq!(facts.without_time, 0);
    assert_eq!(engine.navigation().ephemerides().len(), records);
    // The next rover epoch has no base: no solution of the old one stays.
    events.clear();
    engine.push_rover(&pair.epochs[3].1, &mut events);
    assert!(
        matches!(
            events.last(),
            Some(SessionEvent::Epoch {
                result: Err(rtklib2_core::Error::NoBaseObservations),
                ..
            })
        ),
        "no base"
    );
}

#[test]
fn base_messages_without_a_rover_epoch_give_no_event() {
    let pair = public_pair(2);
    let frames: Vec<Rtcm3Frame> = pair
        .head
        .iter()
        .chain(&pair.epochs[1].0)
        .cycle()
        .take(10_000)
        .cloned()
        .collect();
    let mut events = Vec::new();
    let mut engine = RtkEngine::new();
    engine.push_base(1, &frames, &mut events);
    assert!(events.is_empty(), "before the first epoch");
    engine.push_rover(&pair.epochs[0].1, &mut events);
    events.clear();
    // With the time of the rover the observations are used. They and the station
    // change the facts only; a new navigation record would be an event.
    let observed: Vec<Rtcm3Frame> = frames
        .iter()
        .filter(|frame| ![1019, 1042, 1046].contains(&frame.number()))
        .cycle()
        .take(10_000)
        .cloned()
        .collect();
    events.clear();
    engine.push_base(1, &observed, &mut events);
    assert!(events.is_empty(), "after an epoch");
    assert!(engine.facts().satellites.is_some());
}

#[test]
fn the_debug_text_of_the_facts_holds_no_position() {
    let pair = public_pair(3);
    let (engine, _) = fed(&pair);
    let text = format!("{:?}", engine.facts());
    for name in ["EcefPosition", "Satellite {", "latitude"] {
        assert!(!text.contains(name), "{name}");
    }
}
