// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! SBAS messages in pass 2 of the converter: the line of the SBAS message log and the SBAS
//! record of the navigation file. C: `convsbs`, `src/convrnx.c:1194-1241`.

use std::io;

use rtklib2_core::sat::System;
use rtklib2_core::time::Time;

use super::options::ConvertOptions;
use super::screen::{is_handover_duplicate, screent};
use super::write::{NavTarget, navigation_kind};
use crate::Error;
use crate::navmsg::sbas::{SbasMessage, SbasNav};
use crate::rinex::write_sbas_ephemeris;

/// The SBAS state of pass 2: the SBAS records of the decoder (C `str->nav->seph`), the
/// time of the last message for the guard of a hand-over (C `tend[1]`,
/// `src/convrnx.c:1292`, `1414`) and the count of log lines (C `n[8]`).
#[derive(Default)]
pub(crate) struct SbasState {
    nav: SbasNav,
    guard: Option<Time>,
    pub(crate) log_count: usize,
}

/// Writes one SBAS message: its line in the log and, for a new ephemeris of message type
/// 9, the SBAS record. C: `convsbs`, `src/convrnx.c:1194-1241`, in its order: time of the
/// message (`1202`); screen with start and end, tolerance 0.025 s and no interval
/// (`screent`, `1204`); hand-over guard with the option tolerance, set only by a message
/// that passed the screen (`1207-1208`); satellite: PRN 120 to 158 SBAS, 183 to 191 the
/// QZSS satellite of the PRN plus 10, else nothing (`1210-1221`); excluded satellite
/// (`1222`); log line and its count when the log is open, also for a system that is not
/// in the options (`1225-1228`); with SBAS in the options, a new record of type 9
/// ([`SbasNav::push`], `1230`) to the file of the version: version 3 the mixed file,
/// version 2 the SBAS file (`1198`, `1232-1239`). An output of the kind that is not open
/// writes and counts nothing.
pub(crate) fn convert_sbas(
    options: &ConvertOptions,
    targets: &mut [NavTarget<'_>],
    log: Option<&mut (dyn io::Write + '_)>,
    state: &mut SbasState,
    message: &SbasMessage,
) -> Result<(), Error> {
    // The decoder gives a time of week inside a week (`gpst2time`, `src/rtkcmn.c:1676`).
    let Ok(time) = Time::from_gps_week(message.week, f64::from(message.tow)) else {
        return Ok(());
    };
    if !screent(time, options.start, options.end, None) {
        return Ok(()); // src/convrnx.c:1204
    }
    if is_handover_duplicate(time, state.guard, options.tolerance) {
        return Ok(()); // src/convrnx.c:1207
    }
    state.guard = Some(time); // src/convrnx.c:1208
    let Some(satellite) = message.satellite() else {
        return Ok(()); // src/convrnx.c:1218-1221
    };
    if options.excluded.contains(&satellite) {
        return Ok(()); // src/convrnx.c:1222
    }
    if let Some(log) = log {
        let mut line = String::new();
        message.write_log_line(&mut line)?;
        log.write_all(line.as_bytes())?;
        state.log_count += 1; // src/convrnx.c:1225-1228
    }
    if !options.systems.contains(&System::Sbas) {
        return Ok(()); // src/convrnx.c:1230
    }
    let Some(record) = state.nav.push(message) else {
        return Ok(());
    };
    let Some(kind) = navigation_kind(options.version, System::Sbas) else {
        return Ok(());
    };
    let Some(target) = targets.iter_mut().find(|target| target.kind == kind) else {
        return Ok(());
    };
    let mut text = String::new();
    write_sbas_ephemeris(&mut text, &target.header, &record)?;
    target.sink.write_all(text.as_bytes())?;
    target.count += 1; // src/convrnx.c:1234, 1238
    Ok(())
}
