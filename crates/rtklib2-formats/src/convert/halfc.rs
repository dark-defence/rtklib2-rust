// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The half-cycle correction of the converter (option `-halfc`).
//!
//! Pass 1 keeps for each satellite and slot a list of spans: the epochs with the
//! half-cycle bit set, and how the receiver resolved them. Pass 2 clears the bit at the
//! epochs of a resolved span, and adds or subtracts half a cycle there when the receiver
//! resolved it with "added" or "subtracted".

use std::collections::BTreeMap;

use rtklib2_core::obs::{ObsEpoch, SatObs};
use rtklib2_core::sat::Satellite;
use rtklib2_core::time::Time;

use super::input::slot;
use super::options::InputFormat;
use crate::DTTOL;
use crate::ubx::rawx::{LLI_HALFA, LLI_HALFC, LLI_HALFS, LLI_SLIP};

/// The half cycle that a resolved span adds or subtracts (cycles; half a cycle by
/// definition).
const HALF_CYCLE: f64 = 0.5;

/// The state of a span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpanState {
    /// No half-cycle bit seen yet, or a true slip ended the span.
    New,
    /// The half-cycle bit was set at the last epoch.
    Unresolved,
    /// The receiver resolved the span with half a cycle added.
    Added,
    /// The receiver resolved the span with half a cycle subtracted.
    Subtracted,
    /// The receiver resolved the span with no change.
    Kept,
}

/// One span of a satellite and slot.
#[derive(Clone, Debug, PartialEq)]
struct Span {
    /// First epoch of the unresolved bit.
    start: Time,
    /// Last epoch of the unresolved bit.
    end: Time,
    state: SpanState,
}

impl Span {
    /// A new span at a time.
    fn new(time: Time) -> Span {
        Span {
            start: time,
            end: time,
            state: SpanState::New,
        }
    }
}

/// The spans of every satellite and slot, oldest first (C keeps the newest first). The
/// key is the satellite and the slot of the decoder.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct HalfCycles {
    spans: BTreeMap<(Satellite, usize), Vec<Span>>,
}

impl HalfCycles {
    /// Updates the lists with the signals of one satellite of an epoch. A signal with no
    /// phase is skipped.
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
                spans.push(Span::new(time));
            }
            let Some(open) = spans.last_mut() else {
                continue;
            };
            let lli = signal.lli;
            // A true slip: one with neither "added" nor "subtracted".
            if lli & LLI_SLIP != 0 && lli & (LLI_HALFA | LLI_HALFS) == 0 {
                open.state = SpanState::New;
            }
            if lli & LLI_HALFC != 0 {
                if open.state == SpanState::New {
                    open.start = time;
                }
                open.end = time;
                open.state = SpanState::Unresolved;
            } else if open.state == SpanState::Unresolved {
                open.state = if lli & LLI_HALFA != 0 {
                    SpanState::Added
                } else if lli & LLI_HALFS != 0 {
                    SpanState::Subtracted
                } else {
                    SpanState::Kept
                };
                spans.push(Span::new(time));
            }
        }
    }

    /// Corrects the phases of an epoch and clears the bits. A resolved span (added,
    /// subtracted or kept; the others are skipped) acts on the signals of its slot from
    /// `start` to `end`, both with the tolerance `DTTOL`: "added" adds and "subtracted"
    /// subtracts half a cycle, and each of the three clears `LLI_HALFC`. Every signal
    /// loses `LLI_HALFA` and `LLI_HALFS`.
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
                        SpanState::New | SpanState::Unresolved => continue,
                    };
                    if time - span.start < -DTTOL || time - span.end > DTTOL {
                        continue;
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

    // The expected values are worked out by hand from the RTKLIB-EX source (read),
    // unless a test names a known difference. They are no check against a run of C.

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
            ..SignalObs::new(code)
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
        feed(&mut lists, g05, 1.0, phase, 0); // no list: start one
        assert_eq!(spans(&lists, g05).len(), 1);
        assert_eq!(spans(&lists, g05)[0].state, SpanState::New);
        feed(&mut lists, g05, 2.0, None, LLI_HALFC); // no phase: skipped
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
        // "added" with no open span (state New) changes nothing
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
        // a slip with "added" or "subtracted" is no true slip
        feed(&mut lists, 5, 2.0, phase, LLI_HALFC | LLI_SLIP | LLI_HALFA);
        feed(&mut lists, 5, 3.0, phase, LLI_HALFC | LLI_SLIP | LLI_HALFS);
        let open = &spans(&lists, 5)[0];
        assert_eq!((open.start, open.end), (at(1.0), at(3.0)));
        assert_eq!(open.state, SpanState::Unresolved);
        feed(&mut lists, 5, 4.0, phase, LLI_SLIP); // true slip: state New, entry kept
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
        // the window is inclusive with 0.025 s on both sides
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
        // a span that is not resolved corrects nothing
        let open = resolved(5, LLI_HALFC);
        assert_eq!(corrected(&open, 102.0, phase, 0).0, phase);
    }

    #[test]
    fn resolve_clears_the_half_cycle_bits() {
        let phase = Some(1000.0);
        let all = LLI_SLIP | LLI_HALFC | LLI_HALFA | LLI_HALFS | 0x04;
        // in the window of a resolved span: 0x02 is cleared, and 0x40 and 0x80 too
        let added = resolved(5, LLI_HALFA);
        assert_eq!(corrected(&added, 102.0, phase, all).1, LLI_SLIP | 0x04);
        // a span with no change (kept) clears the bit too, the phase stays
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
        // Known difference KD-CW4 (module doc of `crate::convert::write`): C adds 0.5 to
        // a phase of 0.0 here, so the assert of the phase and LLI pair differs from C in
        // the phase; the bit is cleared as in C. Expected values follow the rule of this
        // crate.
        assert_eq!(corrected(&added, 102.0, None, LLI_HALFC), (None, 0));
    }

    #[test]
    fn two_codes_of_one_slot_share_one_list() {
        // GPS L5 I and L5 Q share slot 2 (the index of L5), and C keeps one list for
        // each satellite and slot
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
