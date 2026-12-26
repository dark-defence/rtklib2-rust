//! The time of a recorded log, taken from its messages: it reads no clock of the
//! computer. A log is read as one stretch of time; when the time jumps, a new stretch
//! begins with a new clock.

use std::time::{Duration, Instant};

use rtklib2_core::time::Time;
use rtklib2_formats::ubx::Frame;
use rtklib2_formats::ubx::rawx::Rawx;
use rtklib2_formats::ubx::rxm_raw::RxmRaw;

use crate::message::Decoded;
use crate::track::receiver_time;

/// A step back of the time by more than this many seconds begins a new stretch (start
/// value, `untested`). A smaller step back is the difference between the clock of the
/// measurements and the time of week of the solution: the time stays.
const MAX_BACK_S: f64 = 1.0;

/// A step ahead of more than this many seconds begins a new stretch: one day (start
/// value, `untested`). A shorter step is a gap inside the stretch.
const MAX_AHEAD_S: f64 = 86_400.0;

/// Milliseconds of one second.
const MS_PER_SECOND: f64 = 1000.0;

/// What one message says about the time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Tick {
    /// The full GPST of a UBX-NAV-PVT with a valid date and time.
    Position(Time),
    /// The full time of raw measurements: UBX-RXM-RAWX or UBX-RXM-RAW.
    Raw(Time),
    /// Only the time of week in ms (`iTOW`); the week is that of the time before.
    OfWeek(u32),
    /// Nothing.
    None,
}

/// What a tick did to the stretch of the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The stretch goes on.
    Same,
    /// The time jumps: the tick is not part of the stretch of this clock, which stays
    /// as it was. Give the tick to a new clock.
    NewStretch,
}

/// The clock of one stretch of a recording. Its time never goes back.
#[derive(Clone, Default)]
pub(crate) struct RecordingClock {
    start: Option<Time>,
    time: Option<Time>,
    /// The times of the NAV-PVT messages, each once, in order.
    positions: Vec<Time>,
    /// The times of the raw measurements, kept while there is no time of a NAV-PVT.
    raws: Vec<Time>,
}

impl RecordingClock {
    /// What the message of `frame`, decoded as `decoded`, says about the time.
    pub(crate) fn tick(frame: &Frame, decoded: &Decoded) -> Tick {
        match decoded {
            Decoded::NavPvt(pvt) => {
                receiver_time(pvt).map_or(Tick::OfWeek(pvt.itow_ms), Tick::Position)
            }
            Decoded::NavHpPosLlh(hp) => Tick::OfWeek(hp.itow_ms),
            Decoded::NavDop(dop) => Tick::OfWeek(dop.itow_ms),
            Decoded::NavSat(sat) => Tick::OfWeek(sat.itow_ms),
            Decoded::NavSig(sig) => Tick::OfWeek(sig.itow_ms),
            Decoded::Other { .. } => raw_time(frame).map_or(Tick::None, Tick::Raw),
            Decoded::AckAck(_)
            | Decoded::AckNak(_)
            | Decoded::MonRf(_)
            | Decoded::MonVer(_)
            | Decoded::NavSvin(_) => Tick::None,
        }
    }

    /// The time that `tick` says, after the ticks so far. A time of week before the
    /// first full time says nothing: it has no week.
    pub(crate) fn time_of(&self, tick: Tick) -> Option<Time> {
        match tick {
            Tick::Position(time) | Tick::Raw(time) => Some(time),
            Tick::OfWeek(ms) => time_of_week(ms, self.time?),
            Tick::None => None,
        }
    }

    /// The clock without its lists of epochs, to go on from where this one is.
    pub(crate) fn brief(&self) -> RecordingClock {
        RecordingClock {
            start: self.start,
            time: self.time,
            ..RecordingClock::default()
        }
    }

    /// Takes the next tick of the log.
    pub(crate) fn on(&mut self, tick: Tick) -> Step {
        let Some(time) = self.time_of(tick) else {
            return Step::Same;
        };
        if let Some(last) = self.time {
            let step_s = time - last;
            if !(-MAX_BACK_S..=MAX_AHEAD_S).contains(&step_s) {
                return Step::NewStretch;
            }
        }
        match tick {
            Tick::Position(time) => {
                self.raws = Vec::new();
                push_later(&mut self.positions, time);
            }
            Tick::Raw(time) if self.positions.is_empty() => push_later(&mut self.raws, time),
            _ => {}
        }
        self.start.get_or_insert(time);
        if self.time.is_none_or(|last| time > last) {
            self.time = Some(time);
        }
        Step::Same
    }

    /// The time of the newest message; `None` before the first full time.
    pub(crate) fn time(&self) -> Option<Time> {
        self.time
    }

    /// The first full time of the stretch. Messages before it belong to it.
    pub(crate) fn start(&self) -> Option<Time> {
        self.start
    }

    /// The made-up instant of the newest message, when `base` stands for the start.
    pub(crate) fn at(&self, base: Instant) -> Instant {
        let since_start_s = match (self.start, self.time) {
            (Some(start), Some(time)) => time - start,
            _ => 0.0,
        };
        base + Duration::try_from_secs_f64(since_start_s).unwrap_or_default()
    }

    /// The times of the epochs, each once, in order: those of the NAV-PVT messages, or
    /// without one those of the raw measurements. The time of a NAV-PVT is its own,
    /// which can be a little before the start.
    pub(crate) fn epochs(&self) -> &[Time] {
        if self.positions.is_empty() {
            &self.raws
        } else {
            &self.positions
        }
    }
}

/// The time of the time of week `ms` (`iTOW`) in the GPS week that puts it nearest to
/// `near`.
pub(crate) fn time_of_week(ms: u32, near: Time) -> Option<Time> {
    let tow_s = f64::from(ms) / MS_PER_SECOND;
    let time = Time::from_gps_week(near.to_gps_week().0, tow_s).ok()?;
    Some(time.adjust_week(near))
}

/// Adds `time` when it is after the last one.
fn push_later(times: &mut Vec<Time>, time: Time) {
    if times.last().is_none_or(|last| time > *last) {
        times.push(time);
    }
}

/// The measurement time of a message of raw measurements. A week of 0 and a time of
/// week that the library refuses give no time.
fn raw_time(frame: &Frame) -> Option<Time> {
    let (week, tow_s) = if let Some(Ok(rawx)) = frame.decode::<Rawx>() {
        (rawx.week, rawx.rcv_tow_s)
    } else {
        let raw = frame.decode::<RxmRaw>()?.ok()?;
        (raw.week, f64::from(raw.itow_ms) / MS_PER_SECOND)
    };
    if week == 0 {
        return None;
    }
    Time::from_gps_week(i32::from(week), tow_s).ok()
}

#[cfg(test)]
mod tests;
