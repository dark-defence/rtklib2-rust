//! The live RTK position of one receiver: the `RtkSession` of `rtklib2-stream` with the
//! raw measurements of the port and the base data of a caster.
//!
//! The I/O thread holds an [`RtkEngine`] in its [`crate::live_spp::SppFeed`]. Rover
//! frames give the events of the live position. Base messages give no epoch: the
//! observations and the station only change the [`BaseFacts`]. A navigation record of
//! the base gives an event, which goes out with the next read of the port. An equal
//! event that still waits takes its place, so the events that wait stay as few as the
//! satellites, however long the port is silent.
//!
//! Privacy rule. The position of the base is live data: nothing here prints or logs
//! it, and the facts do not hold it.

use rtklib2_formats::rtcm3::Rtcm3Frame;
use rtklib2_formats::ubx::Frame;
use rtklib2_stream::rtk_session::{RtkSession, RtkSessionEvent, RtkSessionOptions};
use rtklib2_stream::session::{SessionEvent, SessionStats};

use rtklib2_core::ephemeris::Navigation;

use crate::corrections::distance_m;

/// The options of the live RTK position: the defaults of the library. The session and
/// the text of the view both take them from here.
pub(crate) fn rtk_options() -> RtkSessionOptions {
    RtkSessionOptions::default()
}

/// What the view shows of the base. No type of the live RTK position with `Debug` can
/// hold a position: these facts hold none, and the engine and the feed have no `Debug`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct BaseFacts {
    /// The satellite records of the newest base epoch; `None` before the first one.
    pub(crate) satellites: Option<usize>,
    /// The base station has sent its position.
    pub(crate) position_known: bool,
    /// The time of the newest rover epoch minus that of its base epoch, in s.
    pub(crate) age_s: Option<f64>,
    /// The distance from the newest solution to the base, in m; `None` without one.
    pub(crate) baseline_m: Option<f64>,
    /// Base messages that the session refused.
    pub(crate) bad_messages: u64,
    /// Base messages that came before the first time of the rover.
    pub(crate) without_time: u64,
}

/// The RTK session of one receiver and the number of the caster connection that feeds
/// it.
#[derive(Clone)]
pub(crate) struct RtkEngine {
    session: RtkSession,
    /// The greatest connection number that gave messages; 0 before the first one.
    connection: u32,
    facts: BaseFacts,
}

impl RtkEngine {
    /// An engine with no data.
    pub(crate) fn new() -> RtkEngine {
        RtkEngine {
            session: RtkSession::new(rtk_options())
                .expect("the default options of the library are valid"),
            connection: 0,
            facts: BaseFacts::default(),
        }
    }

    /// Takes one frame of the receiver and appends the events of its epoch and its
    /// navigation data to `out`.
    pub(crate) fn push_rover(&mut self, frame: &Frame, out: &mut Vec<SessionEvent>) {
        let mut events = Vec::new();
        self.session.push_rover_frame(frame, &mut events);
        self.take(events, out);
    }

    /// Takes the messages of the caster connection `connection`. A later connection is
    /// a new base: the old one goes first. Messages of an earlier connection, and a
    /// call without messages, change nothing.
    pub(crate) fn push_base(
        &mut self,
        connection: u32,
        frames: &[Rtcm3Frame],
        out: &mut Vec<SessionEvent>,
    ) {
        if frames.is_empty() || connection < self.connection {
            return;
        }
        if connection > self.connection {
            self.connection = connection;
            self.session.clear_base();
            self.facts = BaseFacts::default();
        }
        let mut events = Vec::new();
        for frame in frames {
            self.session.push_base_frame(frame, &mut events);
        }
        let mut given = Vec::new();
        self.take(events, &mut given);
        for event in given {
            // The library gives an event for each record, also for one of two that
            // come in turn.
            if !out.contains(&event) {
                out.push(event);
            }
        }
        let stats = self.session.stats();
        self.facts.position_known = self.session.base_position().is_some();
        self.facts.bad_messages = stats.base_bad_messages;
        self.facts.without_time = stats.base_without_time;
    }

    /// Gives the events of the RTK session to `out` as events of the live position.
    /// Those of the base only change the facts.
    fn take(&mut self, events: Vec<RtkSessionEvent>, out: &mut Vec<SessionEvent>) {
        for event in events {
            let event = match event {
                RtkSessionEvent::Ephemeris { satellite } => SessionEvent::Ephemeris { satellite },
                RtkSessionEvent::Klobuchar => SessionEvent::Klobuchar,
                RtkSessionEvent::QzssKlobuchar => SessionEvent::QzssKlobuchar,
                RtkSessionEvent::Stopped { error } => SessionEvent::Stopped { error },
                RtkSessionEvent::Epoch { time, result, base } => {
                    self.facts.age_s = base.map(|base| time - base);
                    let base_position = self.session.base_position();
                    self.facts.baseline_m =
                        result
                            .as_ref()
                            .ok()
                            .zip(base_position)
                            .map(|(solution, base)| {
                                distance_m(solution.position.into_array(), base.into_array())
                            });
                    SessionEvent::Epoch { time, result }
                }
                RtkSessionEvent::BaseEpoch { satellites, .. } => {
                    self.facts.satellites = Some(satellites);
                    continue;
                }
                // `RtkSessionEvent` is `#[non_exhaustive]`; the station shows in
                // `base_position`.
                _ => continue,
            };
            out.push(event);
        }
    }

    /// What the view shows of the base.
    pub(crate) fn facts(&self) -> BaseFacts {
        self.facts
    }

    /// The counters of the input of the receiver.
    pub(crate) fn stats(&self) -> SessionStats {
        self.session.stats().rover
    }

    /// The navigation data that the session holds.
    pub(crate) fn navigation(&self) -> &Navigation {
        self.session.navigation()
    }

    /// True when the calculation has stopped.
    pub(crate) fn is_stopped(&self) -> bool {
        self.session.stopped().is_some()
    }
}

#[cfg(test)]
pub(crate) mod tests;
