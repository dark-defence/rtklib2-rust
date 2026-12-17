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
