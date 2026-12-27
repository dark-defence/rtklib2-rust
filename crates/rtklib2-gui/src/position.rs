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

/// An age that says as this with one decimal is told as under a tenth of a second.
const NO_TENTH: &str = "0.0";

/// `name` with what the map says after it for a position of `age_s` seconds before the
/// moment that is looked at; `None` for a position of that moment.
pub(crate) fn with_age(name: String, age_s: Option<f64>) -> String {
    match age_s {
        Some(age) => format!("{name}, {}", before_text(age)),
        None => name,
    }
}

/// How long before the moment a position of `age_s` seconds before it is: from
/// [`MINUTES_FROM`] on in whole minutes, as the words of a position without data.
pub(crate) fn before_text(age_s: f64) -> String {
    if age_s >= MINUTES_FROM.as_secs_f64() {
        let minutes = Duration::from_secs_f64(age_s).as_secs() / SECONDS_PER_MINUTE;
        return format!("{minutes} min before");
    }
    let tenths = format!("{age_s:.1}");
    if tenths == NO_TENTH {
        "under 0.1 s before".to_owned()
    } else {
        format!("{tenths} s before")
    }
}

/// The name of a new receiver, before its number.
pub(crate) const RECEIVER_NAME: &str = "Receiver";

/// What the word of a position that the receiver holds as a base says.
pub(crate) const BASE_TEXT: &str = "base point";

/// The names of one receiver and of its positions, as the list and the map say them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Names {
    /// The name of the receiver: at the head of its rows, and on the map for its two
    /// positions together.
    pub(crate) head: String,
    /// The position that it reports.
    pub(crate) raw: String,
    /// The position that rtklib2 computes.
    pub(crate) processed: String,
    /// The position that it reports while it holds it as a base.
    pub(crate) base: String,
}

impl Names {
    /// The names of the receiver `head`.
    pub(crate) fn new(head: String) -> Names {
        Names {
            raw: format!("{head}, raw"),
            processed: format!("{head}, processed"),
            base: format!("{head}, {BASE_TEXT}"),
            head,
        }
    }
}

/// Where a position stands. The first line that fits wins, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PositionState {
    /// The calculation is off.
    Off,
    /// The calculation has stopped by an error.
    Stopped,
    /// No port is open.
    NotConnected,
    /// The receiver sends that it has no fix.
    NoFix,
    /// The newest epoch of rtklib2 has no solution and is not stale. The run had one
    /// before, or it is RTK with too few common satellites.
    NoSolution,
    /// No point since the connect, or since the calculation started again.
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

impl States {
    /// The state that the row of rtklib2 says in place of its number: one that is not
    /// live and not of the kind of the state at the head of the rows.
    pub(crate) fn own_processed(self) -> Option<PositionState> {
        let kind = std::mem::discriminant(&self.processed);
        let own = !self.processed.is_current() && kind != std::mem::discriminant(&self.raw);
        own.then_some(self.processed)
    }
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
        SppState::NotStarted
        | SppState::WaitsForMeasurements
        | SppState::WaitsForBase
        | SppState::WaitsForBasePosition
        | SppState::WaitsForOrbits => PositionState::Waiting,
        // Orbits come one by one, and base data can be old at the start: no solution
        // before the first one is a start then.
        SppState::NoSolution | SppState::BaseTooOld if !calculation.solved => {
            PositionState::Waiting
        }
        SppState::NoSolution | SppState::BaseTooOld | SppState::NoBaseSolution
            if calculation.fresh =>
        {
            PositionState::NoSolution
        }
        SppState::NoSolution
        | SppState::BaseTooOld
        | SppState::NoBaseSolution
        | SppState::Solution => by_age(newest, now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    // The lines of the table of states, the first that fits wins.
    #[test]
    fn the_state_of_the_position_of_the_receiver() {
        let base = Instant::now();
        let text = |connected, no_fix, point, ms| {
            raw_state(connected, no_fix, point, after(base, ms)).text()
        };
        let point = Some((base, false));
        let station = Some((base, true));
        assert_eq!(text(false, true, station, 0), "not connected");
        assert_eq!(text(true, true, None, 0), "no fix");
        assert_eq!(text(true, true, point, 60_000), "no fix");
        assert_eq!(text(true, false, None, 0), "waiting");
        assert_eq!(text(true, false, point, 2_900), "live");
        assert_eq!(text(true, false, point, 3_100), "no data for 3 s");
        assert_eq!(text(true, false, point, 119_000), "no data for 119 s");
        assert_eq!(text(true, false, point, 120_000), "no data for 2 min");
        assert_eq!(text(true, false, point, 3_600_000), "no data for 60 min");
        assert_eq!(text(true, false, station, 2_900), "base point");
        assert_eq!(text(true, false, station, 3_100), "no data for 3 s");
    }

    #[test]
    fn the_state_of_the_position_of_rtklib2() {
        use SppState::{
            BaseTooOld, NoBaseSolution, NoSolution, NotStarted, Off, Solution, Stopped,
        };
        let base = Instant::now();
        let text = |solution, solved, fresh, connected, point, ms| {
            let calculation = Calculation {
                solution,
                solved,
                fresh,
            };
            processed_state(calculation, connected, point, after(base, ms)).text()
        };
        let point = Some(base);
        assert_eq!(text(Off, true, true, false, point, 0), "off");
        assert_eq!(text(Stopped, true, true, false, point, 0), "stopped");
        assert_eq!(
            text(NotStarted, false, false, false, point, 0),
            "not connected"
        );
        assert_eq!(text(NotStarted, false, false, true, None, 0), "waiting");
        let waits = SppState::WaitsForMeasurements;
        assert_eq!(text(waits, false, false, true, None, 0), "waiting");
        let waits = SppState::WaitsForOrbits;
        assert_eq!(text(waits, false, true, true, None, 0), "waiting");
        for waits in [SppState::WaitsForBase, SppState::WaitsForBasePosition] {
            assert_eq!(text(waits, true, true, true, point, 0), "waiting");
        }
        assert_eq!(text(NoSolution, false, true, true, None, 0), "waiting");
        assert_eq!(text(BaseTooOld, false, true, true, None, 0), "waiting");
        assert_eq!(text(BaseTooOld, true, true, true, point, 0), "no solution");
        assert_eq!(
            text(NoBaseSolution, false, true, true, None, 0),
            "no solution"
        );
        assert_eq!(
            text(NoSolution, true, true, true, point, 60_000),
            "no solution"
        );
        assert_eq!(
            text(NoSolution, true, false, true, point, 3_100),
            "no data for 3 s"
        );
        assert_eq!(text(Solution, true, true, true, None, 0), "waiting");
        assert_eq!(text(Solution, true, true, true, point, 2_900), "live");
        assert_eq!(
            text(Solution, true, false, true, point, 3_100),
            "no data for 3 s"
        );
        assert_eq!(
            text(Solution, true, false, true, point, 119_000),
            "no data for 119 s"
        );
        assert_eq!(
            text(Solution, true, false, true, point, 120_000),
            "no data for 2 min"
        );
        assert_eq!(
            text(Solution, true, false, true, point, 3_600_000),
            "no data for 60 min"
        );
    }

    #[test]
    fn the_row_of_rtklib2_says_its_own_state_only() {
        use PositionState::{BasePoint, Live, NoData, NoSolution, Waiting};
        let age = |seconds| NoData(Duration::from_secs(seconds));
        let own = |raw, processed| States { raw, processed }.own_processed();
        assert_eq!(own(Live, Live), None);
        assert_eq!(own(BasePoint, Live), None);
        assert_eq!(own(Live, NoSolution), Some(NoSolution));
        assert_eq!(own(Live, Waiting), Some(Waiting));
        assert_eq!(own(Waiting, Waiting), None);
        // Two ages of one kind: the head says it.
        assert_eq!(own(age(12), age(11)), None);
        assert_eq!(own(Live, age(5)), Some(age(5)));
    }

    #[test]
    fn a_name_takes_the_state_when_the_position_is_not_live() {
        let after = |state: PositionState, name| state.after_name(name);
        assert_eq!(after(PositionState::Live, "Receiver"), "Receiver");
        assert_eq!(after(PositionState::NoFix, "Receiver"), "Receiver, no fix");
        let base = PositionState::BasePoint;
        assert_eq!(after(base, "Receiver"), "Receiver, base point");
        assert_eq!(after(base, "Receiver, base point"), "Receiver, base point");
        assert!(base.is_current() && !PositionState::NoFix.is_current());
    }

    #[test]
    fn the_age_of_a_held_mark_is_in_tenths_and_from_two_minutes_in_minutes() {
        assert_eq!(before_text(0.02), "under 0.1 s before");
        assert_eq!(before_text(0.3), "0.3 s before");
        assert_eq!(before_text(29.0), "29.0 s before");
        assert_eq!(before_text(300.0), "5 min before");
        assert_eq!(with_age("a".to_owned(), None), "a");
        assert_eq!(with_age("a".to_owned(), Some(0.3)), "a, 0.3 s before");
    }
}
