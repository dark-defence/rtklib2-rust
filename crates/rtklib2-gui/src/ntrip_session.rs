//! The connection to an NTRIP caster: the position that is sent to it.
//!
//! A caster that makes corrections for the place of the rover needs a GGA sentence of
//! that place. [`gga_fix`] makes its values from the newest UBX-NAV-PVT, and
//! [`GgaTimer`] says when to send them. Both have no thread and no clock of their own.

use std::time::{Duration, Instant};

use rtklib2_core::spp::SolutionStatus;
use rtklib2_formats::nmea::{GgaFix, gga_quality};

use crate::message::{LiveData, STALE_LIMIT, is_stale};
use crate::track::{SolutionKind, receiver_kind, receiver_time};

/// Time between two GGA sentences to the caster (start value, `untested`).
pub(crate) const GGA_PERIOD: Duration = Duration::from_secs(10);

/// The values of the GGA sentence of the newest UBX-NAV-PVT, with the HDOP of
/// UBX-NAV-DOP when that is not stale at `now`. `None` when there is no position, no
/// date and time, or no valid fix of the antenna.
#[allow(dead_code, reason = "used by the window of the caster")]
pub(crate) fn gga_fix(live: &LiveData, now: Instant) -> Option<GgaFix> {
    let pvt = &live.pvt.as_ref()?.value;
    let position = pvt.position?;
    if !pvt.gnss_fix_ok {
        return None;
    }
    let status = match receiver_kind(pvt) {
        SolutionKind::Fix => SolutionStatus::Fix,
        SolutionKind::Float => SolutionStatus::Float,
        SolutionKind::Corrected => SolutionStatus::Dgps,
        SolutionKind::Single => SolutionStatus::Single,
        SolutionKind::Other => return None,
    };
    // The time of the epoch, not the UTC fields: their fraction of a second can be
    // negative.
    let utc = receiver_time(pvt)?.gps_to_utc().to_calendar();
    let mut fix = GgaFix::new(
        utc,
        position.lat_deg,
        position.lon_deg,
        position.height_m,
        gga_quality(status),
        usize::from(pvt.num_sv),
    );
    fix.geoid_separation = Some(position.height_m - position.hmsl_m);
    fix.hdop = live
        .dop
        .as_ref()
        .filter(|dop| !dop.is_stale(now))
        .map(|dop| dop.value.hdop);
    Some(fix)
}

/// Says when a GGA sentence goes to the caster.
#[allow(dead_code, reason = "used by the thread of the caster")]
#[derive(Default)]
pub(crate) struct GgaTimer {
    on: bool,
    /// The newest fix and when its message arrived.
    fix: Option<(GgaFix, Instant)>,
    last_sent: Option<Instant>,
}

#[allow(dead_code, reason = "used by the thread of the caster")]
impl GgaTimer {
    /// Switches the sending on or off.
    pub(crate) fn set_on(&mut self, on: bool) {
        self.on = on;
    }

    /// Takes a fix whose message arrived at `at`.
    pub(crate) fn set_fix(&mut self, fix: GgaFix, at: Instant) {
        self.fix = Some((fix, at));
    }

    /// The fix to send at `now`, and notes it as sent: the sending is on, the fix is at
    /// most [`STALE_LIMIT`] old and [`GGA_PERIOD`] has passed since the last one.
    pub(crate) fn take_due(&mut self, now: Instant) -> Option<&GgaFix> {
        let (fix, at) = self.fix.as_ref()?;
        let waits = self
            .last_sent
            .is_some_and(|sent| now.saturating_duration_since(sent) < GGA_PERIOD);
        if !self.on || waits || is_stale(*at, now, STALE_LIMIT) {
            return None;
        }
        self.last_sent = Some(now);
        Some(fix)
    }
}

#[cfg(test)]
mod tests;
