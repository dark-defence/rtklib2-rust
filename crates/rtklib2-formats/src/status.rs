// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The solution status file of RTKLIB (`.stat`).
//!
//! [`StatusWriter`] writes the lines of one epoch after each solution of the RTK engine,
//! [`rtklib2_core::rtk::Rtk::solve`].
//!
//! # Known differences from RTKLIB-EX
//!
//! - KD-ST3: RTKLIB-EX puts the text of one epoch into a buffer of 32769 bytes without a
//!   check, so a longer text writes past its end. The writer has no limit.
//! - KD-ST4: RTKLIB-EX does not look at the result of a write, so a full disk leaves a cut
//!   file with no message. The writer returns the error.

use std::fmt::Write as _;
use std::io::Write;

use rtklib2_core::rtk::{Rtk, RtkStates};
use rtklib2_core::spp::Solution;

use crate::Error;

/// Writes the lines of a solution status file.
pub struct StatusWriter<W: Write> {
    output: W,
    /// The text of one epoch; its memory is used again.
    text: String,
}

/// The first fields of every line except `$SAT`: GPS week, time of week (s) and the
/// status number of the solution.
#[derive(Clone, Copy)]
struct Stamp {
    week: i64,
    tow: f64,
    status: u8,
}

impl<W: Write> StatusWriter<W> {
    /// A writer into `output`.
    pub fn new(output: W) -> StatusWriter<W> {
        StatusWriter {
            output,
            text: String::new(),
        }
    }

    /// Writes the lines of one epoch. `solution` is the `Ok` value of the last
    /// [`Rtk::solve`] of `rtk`; call this before the next `solve`.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the output does not take the text. The text of the epoch goes to
    /// the output in one `write_all` call.
    pub fn write_rtk(&mut self, solution: &Solution, rtk: &Rtk) -> Result<(), Error> {
        self.text.clear();
        let (week, tow) = solution.time.to_gps_week();
        let stamp = Stamp {
            week: i64::from(week),
            tow,
            status: solution.status.q(),
        };
        let states = rtk.states();
        let fixed = rtk.fixed_states();
        position_line(
            &mut self.text,
            stamp,
            position_of(Some(&states)),
            position_of(fixed.as_ref()),
        );
        self.output.write_all(self.text.as_bytes())?;
        Ok(())
    }

    /// Returns the output.
    pub fn into_inner(self) -> W {
        self.output
    }
}

/// The position of `states` (ECEF, m), zero without it.
fn position_of(states: Option<&RtkStates>) -> [f64; 3] {
    states
        .and_then(|states| states.position)
        .map_or([0.0; 3], |position| position.into_array())
}

/// The line `$POS`: the position of the float states and of the fixed states (ECEF, m).
fn position_line(text: &mut String, stamp: Stamp, float: [f64; 3], fixed: [f64; 3]) {
    let Stamp { week, tow, status } = stamp;
    let ([x, y, z], [fx, fy, fz]) = (float, fixed);
    // writing into a `String` cannot fail
    let _ = writeln!(
        text,
        "$POS,{week},{tow:.3},{status},{x:.4},{y:.4},{z:.4},{fx:.4},{fy:.4},{fz:.4}"
    );
}

#[cfg(test)]
mod tests;
