// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Pass 2 of the converter: writes the observation and navigation records of the RINEX
//! files after the scan of pass 1.
//!
//! C: the second part of `convrnx_s` (`src/convrnx.c:1340-1432`) with `convobs`
//! (`src/convrnx.c:1038-1098`), `convnav` (`src/convrnx.c:1100-1192`), `save_slips`
//! (`src/convrnx.c:1001-1008`), `rest_slips` (`src/convrnx.c:1010-1020`), `cmpobs`
//! (`src/convrnx.c:1032-1036`), `write_header` (`src/convrnx.c:871-884`) and `closefile`
//! (`src/convrnx.c:917-933`).
//!
//! Known differences from C:
//!
//! - KD-CW1. No SBAS navigation records. C writes the SBAS ephemeris of an SBAS message
//!   of type 9 (`convsbs`, `src/convrnx.c:1230-1240`; the SBAS branch of `convnav`,
//!   `src/convrnx.c:1142-1151`). The library decodes no SBAS message, so pass 2 writes
//!   none. The count of records is lower by the number that C writes for SBAS.
//! - KD-CW2. A write error of an output stops pass 2 with [`crate::Error::Io`]. C ignores the
//!   errors of `fprintf` and goes on.
//!
//! An input that cannot be opened is an error, as in pass 1 (KD-CS1 of
//! [`crate::convert::scan`]); C skips it (`src/convrnx.c:1402`).

use std::collections::BTreeSet;

use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::Satellite;

use super::input::slot;
use super::options::InputFormat;
use crate::ubx::rawx::LLI_SLIP;

/// The slips that wait for the next written epoch: the satellite and the slot of the
/// signal. C: `str->slips[sat-1][j]`.
#[derive(Default)]
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) struct Slips(BTreeSet<(Satellite, usize)>);

/// Keeps the slip bit of every signal of the epoch. C: `save_slips`,
/// `src/convrnx.c:1001-1008`: a signal with `LLI_SLIP` sets the flag of its slot.
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) fn save_slips(slips: &mut Slips, format: InputFormat, epoch: &ObsEpoch) {
    for satellite in &epoch.satellites {
        let system = satellite.satellite.system();
        for signal in &satellite.signals {
            if signal.lli & LLI_SLIP == 0 {
                continue;
            }
            if let Some(slot) = slot(format, system, signal.code) {
                slips.0.insert((satellite.satellite, slot));
            }
        }
    }
}

/// Sets the slip bit on the signals that have a waiting flag and a phase, and removes the
/// flag. C: `rest_slips`, `src/convrnx.c:1010-1020`: `L!=0.0` (here a phase that is
/// there; the decoders give `None` for 0.0).
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) fn restore_slips(slips: &mut Slips, format: InputFormat, epoch: &mut ObsEpoch) {
    for satellite in &mut epoch.satellites {
        let system = satellite.satellite.system();
        for signal in &mut satellite.signals {
            if signal.phase.is_none() {
                continue;
            }
            let Some(slot) = slot(format, system, signal.code) else {
                continue;
            };
            if slips.0.remove(&(satellite.satellite, slot)) {
                signal.lli |= LLI_SLIP;
            }
        }
    }
}

/// Sorts the satellites of an epoch by the satellite number of C. C: `cmpobs`,
/// `src/convrnx.c:1032-1036`, in `qsort` of `convobs` (`src/convrnx.c:1083-1085`); the
/// order of [`Satellite`] is the order of `satno` (`src/rtkcmn.c:398-430`). A satellite
/// occurs once in an epoch, so the order is complete.
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) fn sort_satellites(epoch: &mut ObsEpoch) {
    epoch
        .satellites
        .sort_by_key(|satellite| satellite.satellite);
}

#[cfg(test)]
mod tests {
    use rtklib2_core::obs::{SatObs, SignalObs};
    use rtklib2_core::sat::System;
    use rtklib2_core::signal::Code;
    use rtklib2_core::time::Time;

    use super::*;

    fn sat(system: System, prn: u8) -> Satellite {
        Satellite::new(system, prn).unwrap()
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

    fn epoch(satellites: Vec<SatObs>) -> ObsEpoch {
        ObsEpoch {
            time: Time::from_gps_week(1481, 100.0).unwrap(),
            satellites,
            code_selection: None,
        }
    }

    fn one(satellite: Satellite, signals: Vec<SignalObs>) -> SatObs {
        SatObs { satellite, signals }
    }

    #[test]
    fn restore_sets_the_slip_only_on_a_phase() {
        // `save_slips` sets the flag of a slot with `LLI_SLIP` (`src/convrnx.c:1005-1006`);
        // `rest_slips` needs `L!=0.0` and clears the flag (`src/convrnx.c:1015-1017`).
        // Slot of GPS L1 C is 0, of L2 L is 1.
        let g05 = sat(System::Gps, 5);
        let mut slips = Slips::default();
        let format = InputFormat::Ubx;
        save_slips(
            &mut slips,
            format,
            &epoch(vec![one(g05, vec![signal(Code::L1C, Some(1.0), LLI_SLIP)])]),
        );
        // next epoch: phase on slot 0 gets the bit, a flag on slot 1 does not mark slot 0
        let mut next = epoch(vec![one(
            g05,
            vec![
                signal(Code::L1C, Some(1.0), 0),
                signal(Code::L2L, Some(1.0), 0),
            ],
        )]);
        restore_slips(&mut slips, format, &mut next);
        let lli: Vec<u8> = next.satellites[0].signals.iter().map(|s| s.lli).collect();
        assert_eq!(lli, [LLI_SLIP, 0]);
        // third epoch: the flag is gone
        let mut third = epoch(vec![one(g05, vec![signal(Code::L1C, Some(1.0), 0)])]);
        restore_slips(&mut slips, format, &mut third);
        assert_eq!(third.satellites[0].signals[0].lli, 0);
        // a flag on a signal with no phase stays until an epoch with a phase
        save_slips(
            &mut slips,
            format,
            &epoch(vec![one(g05, vec![signal(Code::L2L, Some(1.0), LLI_SLIP)])]),
        );
        let mut no_phase = epoch(vec![one(g05, vec![signal(Code::L2L, None, 0)])]);
        restore_slips(&mut slips, format, &mut no_phase);
        assert_eq!(no_phase.satellites[0].signals[0].lli, 0);
        let mut with_phase = epoch(vec![one(g05, vec![signal(Code::L2L, Some(1.0), 0)])]);
        restore_slips(&mut slips, format, &mut with_phase);
        assert_eq!(with_phase.satellites[0].signals[0].lli, LLI_SLIP);
    }

    #[test]
    fn sort_satellites_follows_the_c_numbers() {
        // `satno` order (`src/rtkcmn.c:398-430`): GPS, GLONASS, Galileo, QZSS, BeiDou,
        // NavIC, SBAS; `cmpobs` compares `sat` (`src/convrnx.c:1032-1036`)
        let order = [
            (System::Sbas, 129),
            (System::BeiDou, 1),
            (System::Gps, 18),
            (System::Navic, 1),
            (System::Galileo, 5),
            (System::Qzss, 193),
            (System::Glonass, 1),
        ];
        let mut input = epoch(
            order
                .iter()
                .map(|&(system, prn)| one(sat(system, prn), Vec::new()))
                .collect(),
        );
        sort_satellites(&mut input);
        let found: Vec<(System, u8)> = input
            .satellites
            .iter()
            .map(|s| (s.satellite.system(), s.satellite.prn()))
            .collect();
        assert_eq!(
            found,
            [
                (System::Gps, 18),
                (System::Glonass, 1),
                (System::Galileo, 5),
                (System::Qzss, 193),
                (System::BeiDou, 1),
                (System::Navic, 1),
                (System::Sbas, 129),
            ]
        );
    }
}
