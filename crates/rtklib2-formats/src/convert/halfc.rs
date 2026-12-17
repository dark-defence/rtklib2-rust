// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The half-cycle correction of the converter (option `-halfc`).
//!
//! C: `add_halfc`, `update_halfc` and `resolve_halfc` (`src/convrnx.c:655-754`). Pass 1
//! keeps for each satellite and slot a list of spans: the epochs with the half-cycle bit
//! set, and how the receiver resolved them. Pass 2 adds or subtracts half a cycle at the
//! epochs of a resolved span.

use std::collections::BTreeMap;

use rtklib2_core::obs::{ObsEpoch, SatObs};
use rtklib2_core::sat::Satellite;
use rtklib2_core::time::Time;

use super::input::slot;
use super::options::InputFormat;
use crate::DTTOL;
use crate::ubx::rawx::{LLI_HALFA, LLI_HALFC, LLI_HALFS, LLI_SLIP};

/// The half cycle that a resolved span adds or subtracts (cycles). C: `0.5`,
/// `src/convrnx.c:744`, `747`.
const HALF_CYCLE: f64 = 0.5;

/// The state of a span. C: `stat` of `halfc_t` (`src/convrnx.c:66-70`), 0 to 4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpanState {
    /// No half-cycle bit seen yet, or a true slip ended the span (0).
    New,
    /// The half-cycle bit was set at the last epoch (1).
    Unresolved,
    /// The receiver resolved the span with half a cycle added (2).
    Added,
    /// The receiver resolved the span with half a cycle subtracted (3).
    Subtracted,
    /// The receiver resolved the span with no change (4).
    Kept,
}

/// One span of a satellite and slot. C: `halfc_t`, `ts`, `te` and `stat`.
#[derive(Clone, Debug, PartialEq)]
struct Span {
    /// First epoch of the unresolved bit (`ts`).
    start: Time,
    /// Last epoch of the unresolved bit (`te`).
    end: Time,
    state: SpanState,
}

impl Span {
    /// A new span at a time. C: `add_halfc`, `src/convrnx.c:655-665`.
    fn new(time: Time) -> Span {
        Span {
            start: time,
            end: time,
            state: SpanState::New,
        }
    }
}

/// The spans of every satellite and slot, oldest first (C: newest first). The key is the
/// satellite and the slot of the decoder, as C `halfc[sat-1][j]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct HalfCycles {
    spans: BTreeMap<(Satellite, usize), Vec<Span>>,
}

impl HalfCycles {
    /// Updates the lists with the signals of one satellite of an epoch. C: `update_halfc`,
    /// `src/convrnx.c:667-705`. A signal with no phase is skipped (`L[i]==0.0`, line 672).
    pub(super) fn update(&mut self, format: InputFormat, time: Time, satellite: &SatObs) {
        let system = satellite.satellite.system();
        for signal in &satellite.signals {
            if signal.phase.is_none() {
                continue;
            }
            let Some(slot) = slot(format, system, signal.code) else {
                continue;
            };
            let spans = self.spans.entry((satellite.satellite, slot)).or_default();
            if spans.is_empty() {
                spans.push(Span::new(time)); // lines 675-677
            }
            let Some(open) = spans.last_mut() else {
                continue;
            };
            let lli = signal.lli;
            // A true slip: one with neither "added" nor "subtracted" (lines 679-681).
            if lli & LLI_SLIP != 0 && lli & (LLI_HALFA | LLI_HALFS) == 0 {
                open.state = SpanState::New;
            }
            if lli & LLI_HALFC != 0 {
                if open.state == SpanState::New {
                    open.start = time; // lines 684-686
                }
                open.end = time;
                open.state = SpanState::Unresolved; // lines 688-689
            } else if open.state == SpanState::Unresolved {
                open.state = if lli & LLI_HALFA != 0 {
                    SpanState::Added // lines 692-694
                } else if lli & LLI_HALFS != 0 {
                    SpanState::Subtracted // lines 695-697
                } else {
                    SpanState::Kept // lines 698-700
                };
                spans.push(Span::new(time)); // line 702
            }
        }
    }

    /// Corrects the phases of an epoch and clears the bits. C: `resolve_halfc`,
    /// `src/convrnx.c:730-754`. A span that is resolved with "added" or "subtracted"
    /// corrects the signals of its slot from `start` to `end`, both with the tolerance
    /// `DTTOL` (lines 740-748), and clears `LLI_HALFC` there (line 749). Every signal
    /// loses `LLI_HALFA` and `LLI_HALFS` (line 751).
    ///
    /// A signal with no phase keeps no phase: known difference KD-CW4 of
    /// [`crate::convert::write`].
    pub(super) fn resolve(&self, format: InputFormat, epoch: &mut ObsEpoch) {
        let time = epoch.time;
        for satellite in &mut epoch.satellites {
            let system = satellite.satellite.system();
            for signal in &mut satellite.signals {
                let spans = slot(format, system, signal.code)
                    .and_then(|slot| self.spans.get(&(satellite.satellite, slot)));
                for span in spans.into_iter().flatten().rev() {
                    let correction = match span.state {
                        SpanState::Added => HALF_CYCLE,
                        SpanState::Subtracted => -HALF_CYCLE,
                        SpanState::Kept => 0.0,
                        SpanState::New | SpanState::Unresolved => continue, // line 739
                    };
                    if time - span.start < -DTTOL || time - span.end > DTTOL {
                        continue; // lines 740-741
                    }
                    if let Some(phase) = signal.phase.as_mut() {
                        *phase += correction;
                    }
                    signal.lli &= !LLI_HALFC;
                }
                signal.lli &= !(LLI_HALFA | LLI_HALFS);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::obs::SignalObs;
    use rtklib2_core::sat::System;
    use rtklib2_core::signal::Code;

    // The expected values are worked out from the C lines that the comments of the
    // functions cite. They are no check against a run of C.

    const FORMAT: InputFormat = InputFormat::Ubx;

    fn at(seconds: f64) -> Time {
        Time::from_gps_week(1481, seconds).unwrap()
    }

    fn gps(prn: u8) -> Satellite {
        Satellite::new(System::Gps, prn).unwrap()
    }

    fn signal(code: Code, phase: Option<f64>, lli: u8) -> SignalObs {
        SignalObs {
            code,
            pseudorange: Some(2.0e7),
            phase,
            doppler: None,
            snr: None,
            lli,
        }
    }

    /// Feeds one GPS L1 C signal with a phase (slot 0) at a time.
    fn feed(lists: &mut HalfCycles, prn: u8, seconds: f64, phase: Option<f64>, lli: u8) {
        let signals = vec![signal(Code::L1C, phase, lli)];
        let satellite = SatObs {
            satellite: gps(prn),
            signals,
        };
        lists.update(FORMAT, at(seconds), &satellite);
    }

    fn spans(lists: &HalfCycles, prn: u8) -> &[Span] {
        &lists.spans[&(gps(prn), 0)]
    }

    #[test]
    fn update_follows_the_states_of_c() {
        let mut lists = HalfCycles::default();
        let g05 = 5;
        let phase = Some(1000.0);
        feed(&mut lists, g05, 1.0, phase, 0); // no list: start one (line 675)
        assert_eq!(spans(&lists, g05).len(), 1);
        assert_eq!(spans(&lists, g05)[0].state, SpanState::New);
        feed(&mut lists, g05, 2.0, None, LLI_HALFC); // no phase: skipped (line 672)
        assert_eq!(spans(&lists, g05)[0].state, SpanState::New);
        feed(&mut lists, g05, 3.0, phase, LLI_HALFC); // start only from state New
        feed(&mut lists, g05, 4.0, phase, LLI_HALFC); // the end moves
        let first = &spans(&lists, g05)[0];
        assert_eq!((first.start, first.end), (at(3.0), at(4.0)));
        assert_eq!(first.state, SpanState::Unresolved);
        feed(&mut lists, g05, 5.0, phase, LLI_HALFA); // resolved with add, new span
        feed(&mut lists, g05, 6.0, phase, LLI_HALFC);
        feed(&mut lists, g05, 7.0, phase, LLI_HALFS); // resolved with subtract
        feed(&mut lists, g05, 8.0, phase, LLI_HALFC);
        feed(&mut lists, g05, 9.0, phase, 0); // resolved with no adjust
        let states: Vec<SpanState> = spans(&lists, g05).iter().map(|s| s.state).collect();
        let want = [
            SpanState::Added,
            SpanState::Subtracted,
            SpanState::Kept,
            SpanState::New,
        ];
        assert_eq!(states, want);
        let second = &spans(&lists, g05)[1];
        assert_eq!((second.start, second.end), (at(6.0), at(6.0)));
        // "added" with no open span (state New) changes nothing (line 691)
        feed(&mut lists, g05, 10.0, phase, LLI_HALFA);
        assert_eq!(spans(&lists, g05).len(), 4);
        assert_eq!(spans(&lists, g05)[3].state, SpanState::New);
    }

    #[test]
    fn a_true_slip_ends_the_open_span() {
        let mut lists = HalfCycles::default();
        let phase = Some(1000.0);
        feed(&mut lists, 5, 1.0, phase, LLI_HALFC);
        // a slip with "added" or "subtracted" is no true slip (line 679)
        feed(&mut lists, 5, 2.0, phase, LLI_HALFC | LLI_SLIP | LLI_HALFA);
        feed(&mut lists, 5, 3.0, phase, LLI_HALFC | LLI_SLIP | LLI_HALFS);
        let open = &spans(&lists, 5)[0];
        assert_eq!((open.start, open.end), (at(1.0), at(3.0)));
        assert_eq!(open.state, SpanState::Unresolved);
        feed(&mut lists, 5, 4.0, phase, LLI_SLIP); // true slip: state 0, entry kept
        let reset = &spans(&lists, 5)[0];
        assert_eq!(
            (reset.state, reset.start, reset.end),
            (SpanState::New, at(1.0), at(3.0))
        );
        assert_eq!(spans(&lists, 5).len(), 1);
        feed(&mut lists, 5, 5.0, phase, LLI_HALFC); // from New the start moves again
        let again = &spans(&lists, 5)[0];
        assert_eq!((again.start, again.end), (at(5.0), at(5.0)));
    }
}
