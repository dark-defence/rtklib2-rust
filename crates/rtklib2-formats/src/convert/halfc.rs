// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The half-cycle correction of the converter (option `-halfc`).
//!
//! C: `add_halfc`, `update_halfc` and `resolve_halfc` (`src/convrnx.c:655-754`). Pass 1
//! keeps for each satellite and slot a list of spans: the epochs with the half-cycle bit
//! set, and how the receiver resolved them. Pass 2 clears the bit at the epochs of a
//! resolved span, and adds or subtracts half a cycle there when the receiver resolved it
//! with "added" or "subtracted".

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
            let Some(slot) = slot(format, system, signal) else {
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
    /// `src/convrnx.c:730-754`. A resolved span (state 2, 3 or 4; line 739 skips the
    /// others) acts on the signals of its slot from `start` to `end`, both with the
    /// tolerance `DTTOL` (lines 740-741): "added" adds and "subtracted" subtracts half a
    /// cycle (lines 743-748), and each of the three clears `LLI_HALFC` (line 749). Every
    /// signal loses `LLI_HALFA` and `LLI_HALFS` (line 751).
    ///
    /// A signal with no phase keeps no phase: known difference KD-CW4 of
    /// [`crate::convert::write`].
    pub(super) fn resolve(&self, format: InputFormat, epoch: &mut ObsEpoch) {
        let time = epoch.time;
        for satellite in &mut epoch.satellites {
            let system = satellite.satellite.system();
            for signal in &mut satellite.signals {
                let spans = slot(format, system, signal)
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
            source_slot: None,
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
    fn rtcm_half_cycles_keep_holes_and_equal_code_slots_separate() {
        let mut lists = HalfCycles::default();
        let item = |slot, lli| {
            let mut item = signal(Code::L1C, Some(1000.0), lli);
            item.source_slot = Some(slot);
            item
        };
        let satellite = |lli| SatObs {
            satellite: gps(5),
            signals: vec![item(4, lli)],
        };
        lists.update(InputFormat::Rtcm3, at(1.0), &satellite(LLI_HALFC));
        lists.update(InputFormat::Rtcm3, at(2.0), &satellite(LLI_HALFA));
        let mut epoch = ObsEpoch {
            time: at(1.0),
            satellites: vec![SatObs {
                satellite: gps(5),
                signals: vec![item(4, LLI_HALFC), item(0, LLI_HALFC)],
            }],
            code_selection: None,
        };
        lists.resolve(InputFormat::Rtcm3, &mut epoch);
        assert_eq!(epoch.satellites[0].signals[0].phase, Some(1000.5));
        assert_eq!(epoch.satellites[0].signals[0].lli, 0);
        assert_eq!(epoch.satellites[0].signals[1].phase, Some(1000.0));
        assert_eq!(epoch.satellites[0].signals[1].lli, LLI_HALFC);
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

    /// Lists with one span of G05 L1 C from 100 s to 104 s, resolved by `end_lli` at 105 s.
    fn resolved(prn: u8, end_lli: u8) -> HalfCycles {
        let mut lists = HalfCycles::default();
        let phase = Some(1000.0);
        feed(&mut lists, prn, 100.0, phase, LLI_HALFC);
        feed(&mut lists, prn, 104.0, phase, LLI_HALFC);
        feed(&mut lists, prn, 105.0, phase, end_lli);
        lists
    }

    fn epoch(seconds: f64, prn: u8, signals: Vec<SignalObs>) -> ObsEpoch {
        ObsEpoch {
            time: at(seconds),
            satellites: vec![SatObs {
                satellite: gps(prn),
                signals,
            }],
            code_selection: None,
        }
    }

    /// Resolves one L1 C signal of G05 and gives its phase and LLI.
    fn corrected(
        lists: &HalfCycles,
        seconds: f64,
        phase: Option<f64>,
        lli: u8,
    ) -> (Option<f64>, u8) {
        let mut data = epoch(seconds, 5, vec![signal(Code::L1C, phase, lli)]);
        lists.resolve(FORMAT, &mut data);
        let signal = &data.satellites[0].signals[0];
        (signal.phase, signal.lli)
    }

    #[test]
    fn resolve_uses_the_window_with_dttol() {
        let phase = Some(1000.0);
        let added = resolved(5, LLI_HALFA);
        // the window is inclusive with 0.025 s on both sides (lines 740-741)
        for (seconds, want) in [
            (99.97, 1000.0),
            (99.98, 1000.5),
            (104.02, 1000.5),
            (104.03, 1000.0),
        ] {
            assert_eq!(
                corrected(&added, seconds, phase, 0).0,
                Some(want),
                "{seconds}"
            );
        }
        assert_eq!(
            corrected(&resolved(5, LLI_HALFS), 102.0, phase, 0).0,
            Some(999.5)
        );
        assert_eq!(corrected(&resolved(5, 0), 102.0, phase, 0).0, phase);
        // a span that is not resolved corrects nothing (line 739)
        let open = resolved(5, LLI_HALFC);
        assert_eq!(corrected(&open, 102.0, phase, 0).0, phase);
    }

    #[test]
    fn resolve_clears_the_half_cycle_bits() {
        let phase = Some(1000.0);
        let all = LLI_SLIP | LLI_HALFC | LLI_HALFA | LLI_HALFS | 0x04;
        // in the window of a resolved span: line 749 clears 0x02, line 751 clears 0x40, 0x80
        let added = resolved(5, LLI_HALFA);
        assert_eq!(corrected(&added, 102.0, phase, all).1, LLI_SLIP | 0x04);
        // a span with no change (state 4) clears the bit too, the phase stays
        let kept = resolved(5, 0);
        assert_eq!(corrected(&kept, 102.0, phase, LLI_HALFC), (phase, 0));
        // outside the window and with an open span 0x02 stays; 0x40 and 0x80 go
        assert_eq!(
            corrected(&added, 200.0, phase, all).1,
            LLI_SLIP | LLI_HALFC | 0x04
        );
        let open = resolved(5, LLI_HALFC);
        assert_eq!(
            corrected(&open, 102.0, phase, all).1,
            LLI_SLIP | LLI_HALFC | 0x04
        );
        // a satellite with no list loses 0x40 and 0x80 only
        let mut data = epoch(102.0, 9, vec![signal(Code::L2W, phase, all)]);
        added.resolve(FORMAT, &mut data);
        assert_eq!(
            data.satellites[0].signals[0].lli,
            LLI_SLIP | LLI_HALFC | 0x04
        );
    }

    #[test]
    fn each_slot_has_its_own_list() {
        let mut lists = resolved(5, LLI_HALFA);
        // GPS L2 W is slot 1: no list, so no correction at the same time
        let phase = Some(500.0);
        let both = vec![
            signal(Code::L1C, phase, 0),
            signal(Code::L2W, phase, LLI_HALFC),
        ];
        let mut data = epoch(102.0, 5, both);
        lists.resolve(FORMAT, &mut data);
        let phases: Vec<_> = data.satellites[0].signals.iter().map(|s| s.phase).collect();
        assert_eq!(phases, [Some(500.5), phase]);
        assert_eq!(data.satellites[0].signals[1].lli, LLI_HALFC);
        // a signal of slot 1 starts its own list
        let satellite = SatObs {
            satellite: gps(5),
            signals: vec![signal(Code::L2W, phase, 0)],
        };
        lists.update(FORMAT, at(106.0), &satellite);
        assert_eq!(lists.spans.len(), 2);
        assert_eq!(lists.spans[&(gps(5), 1)].len(), 1);
    }

    #[test]
    fn a_signal_without_phase_keeps_no_phase() {
        let added = resolved(5, LLI_HALFA);
        // C adds 0.5 to a phase of 0.0 here (line 744); the bit is cleared as in C
        assert_eq!(corrected(&added, 102.0, None, LLI_HALFC), (None, 0));
    }

    #[test]
    fn two_codes_of_one_slot_share_one_list() {
        // GPS L5 I and L5 Q share slot 2 of `sig_idx` (the index of L5,
        // `src/rtkcmn.c:618`; `src/rcv/ublox.c:286`, `299`), and C keeps one list for
        // each satellite and slot (`src/convrnx.c:86`, lines 675-702 and 738)
        let mut lists = HalfCycles::default();
        let phase = Some(1000.0);
        for (seconds, code, lli) in [
            (100.0, Code::L5I, LLI_HALFC),
            (104.0, Code::L5I, LLI_HALFC),
            (105.0, Code::L5Q, LLI_HALFA),
        ] {
            let satellite = SatObs {
                satellite: gps(5),
                signals: Vec::from([signal(code, phase, lli)]),
            };
            lists.update(FORMAT, at(seconds), &satellite);
        }
        assert_eq!(lists.spans.len(), 1);
        assert_eq!(lists.spans[&(gps(5), 2)][0].state, SpanState::Added);
        // the span of L5 I, resolved by L5 Q, corrects both codes and clears the bit
        for code in [Code::L5Q, Code::L5I] {
            let mut data = epoch(102.0, 5, Vec::from([signal(code, phase, LLI_HALFC)]));
            lists.resolve(FORMAT, &mut data);
            let got = &data.satellites[0].signals[0];
            assert_eq!((got.phase, got.lli), (Some(1000.5), 0), "{code:?}");
        }
    }
}
