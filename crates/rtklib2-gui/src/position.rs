//! The state of a position of the receiver: the words that stand after its name in the
//! list and on the map. It has no drawing code and reads no clock.

use std::time::{Duration, Instant};

use crate::live_spp::SppState;
use crate::message::{STALE_LIMIT, is_stale};

/// From this age on a position says how old it is in whole minutes (start value,
/// `untested`).
const MINUTES_FROM: Duration = Duration::from_secs(120);

/// The seconds of a minute.
const SECONDS_PER_MINUTE: u64 = 60;

/// What the word of a position that the receiver holds as a base says.
pub(crate) const BASE_TEXT: &str = "base point";

/// Where a position stands. The first line that fits wins, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PositionState {
    /// The calculation is off.
    Off,
    /// No port is open.
    NotConnected,
    /// The calculation has stopped by an error.
    Stopped,
    /// The receiver sends that it has no fix.
    NoFix,
    /// The newest epoch of rtklib2 has no solution.
    NoSolution,
    /// No point since the connect.
    Waiting,
    /// The newest point is older than [`STALE_LIMIT`]: its age.
    NoData(Duration),
    /// The receiver holds the point as a base and does not measure it.
    BasePoint,
    /// New points come.
    Live,
}

impl PositionState {
    /// The words of the state.
    pub(crate) fn text(self) -> String {
        let word = match self {
            PositionState::Off => "off",
            PositionState::NotConnected => "not connected",
            PositionState::Stopped => "stopped",
            PositionState::NoFix => "no fix",
            PositionState::NoSolution => "no solution",
            PositionState::Waiting => "waiting",
            PositionState::NoData(age) if age < MINUTES_FROM => {
                return format!("no data for {} s", age.as_secs());
            }
            PositionState::NoData(age) => {
                return format!("no data for {} min", age.as_secs() / SECONDS_PER_MINUTE);
            }
            PositionState::BasePoint => BASE_TEXT,
            PositionState::Live => "live",
        };
        word.to_owned()
    }

    /// True when the position comes now: its mark keeps its colour.
    pub(crate) fn is_current(self) -> bool {
        matches!(self, PositionState::Live | PositionState::BasePoint)
    }

    /// What the map says after a name: nothing for a position that is live.
    pub(crate) fn after_name(self, name: &str) -> String {
        // A name of a base point says so already.
        let said = self == PositionState::BasePoint && name.ends_with(BASE_TEXT);
        if self == PositionState::Live || said {
            name.to_owned()
        } else {
            format!("{name}, {}", self.text())
        }
    }
}

/// The states of the two positions of the receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct States {
    /// The position that the receiver reports.
    pub(crate) raw: PositionState,
    /// The position that rtklib2 computes.
    pub(crate) processed: PositionState,
}

impl Default for States {
    fn default() -> States {
        States {
            raw: PositionState::Live,
            processed: PositionState::Live,
        }
    }
}

/// The state that the age of the newest point gives: `None` for no point.
fn by_age(newest: Option<Instant>, now: Instant) -> PositionState {
    match newest {
        None => PositionState::Waiting,
        Some(at) if is_stale(at, now, STALE_LIMIT) => {
            PositionState::NoData(now.saturating_duration_since(at))
        }
        Some(_) => PositionState::Live,
    }
}

/// The state of the position of the receiver. `no_fix`: a NAV-PVT that is not stale
/// says that there is no fix. `newest`: when the newest point arrived, and whether the
/// receiver holds it as a base.
pub(crate) fn raw_state(
    connected: bool,
    no_fix: bool,
    newest: Option<(Instant, bool)>,
    now: Instant,
) -> PositionState {
    if !connected {
        return PositionState::NotConnected;
    }
    if no_fix {
        return PositionState::NoFix;
    }
    let state = by_age(newest.map(|(at, _)| at), now);
    match newest {
        Some((_, true)) if state == PositionState::Live => PositionState::BasePoint,
        _ => state,
    }
}

/// What is known about the calculation of rtklib2, for its state.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Calculation {
    /// Where the solution stands.
    pub(crate) solution: SppState,
    /// The run had a solution.
    pub(crate) solved: bool,
    /// The newest epoch is not stale.
    pub(crate) fresh: bool,
}

/// The state of the position of rtklib2. `newest`: when its newest point arrived.
pub(crate) fn processed_state(
    calculation: Calculation,
    connected: bool,
    newest: Option<Instant>,
    now: Instant,
) -> PositionState {
    match calculation.solution {
        SppState::Off => PositionState::Off,
        SppState::Stopped => PositionState::Stopped,
        _ if !connected => PositionState::NotConnected,
        SppState::NotStarted | SppState::WaitsForMeasurements | SppState::WaitsForOrbits => {
            PositionState::Waiting
        }
        // Orbits come one by one: no solution before the first one is a start.
        SppState::NoSolution if !calculation.solved => PositionState::Waiting,
        SppState::NoSolution if calculation.fresh => PositionState::NoSolution,
        SppState::NoSolution | SppState::Solution => by_age(newest, now),
    }
}
