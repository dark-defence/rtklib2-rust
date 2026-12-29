// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Table of Earth orientation values and its value at a time.

use super::EarthOrientation;
use crate::Error;
use crate::math;
use crate::time::Time;
use alloc::vec::Vec;
use core::cmp::Ordering;

/// Earth orientation values of one date, as a record of an ERP file gives them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EarthOrientationRecord {
    /// Modified Julian Date of the values (days, UTC).
    pub mjd: f64,
    /// Pole coordinate x (rad).
    pub xp: f64,
    /// Pole coordinate y (rad).
    pub yp: f64,
    /// Rate of `xp` (rad per day).
    pub xp_rate: f64,
    /// Rate of `yp` (rad per day).
    pub yp_rate: f64,
    /// UT1 minus UTC (s).
    pub ut1_utc: f64,
    /// Length of day: excess over 86,400 s (s per day).
    pub lod: f64,
}

/// Records of Earth orientation values in the order of their dates. The default table has
/// no record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EarthOrientationTable {
    records: Vec<EarthOrientationRecord>,
}

impl EarthOrientationTable {
    /// Table of the records, in any order: they are sorted by date (KD-EO3 of
    /// [`crate::earth`]), records of one date keep their order.
    ///
    /// # Errors
    ///
    /// [`Error::NotFinite`] when a value of a record is not finite.
    pub fn try_new(mut records: Vec<EarthOrientationRecord>) -> Result<Self, Error> {
        let finite = |r: &EarthOrientationRecord| {
            [r.mjd, r.xp, r.yp, r.xp_rate, r.yp_rate, r.ut1_utc, r.lod]
                .iter()
                .all(|v| v.is_finite())
        };
        if !records.iter().all(finite) {
            return Err(Error::NotFinite);
        }
        records.sort_by(|a, b| a.mjd.partial_cmp(&b.mjd).unwrap_or(Ordering::Equal));
        Ok(Self { records })
    }

    /// The records in the order of their dates.
    pub fn records(&self) -> &[EarthOrientationRecord] {
        &self.records
    }

    /// The values at the time `gpst` (GPS time). `None` when the table is empty.
    ///
    /// Between two records the values are linear in time. At or before the first record
    /// and at or after the last one the pole moves with its rates and UT1-UTC with the
    /// length of day, with no limit of the distance: check the dates of
    /// [`records`](Self::records) when the values must be near a record.
    ///
    /// UT1-UTC steps by a second at a leap second. Each record that is used counts with
    /// the leap seconds of the asked time (KD-EO2 of
    /// [`crate::earth`]).
    pub fn at(&self, gpst: Time) -> Option<EarthOrientation> {
        let first = self.records.first()?;
        let last = self.records.last()?;
        let utc = gpst.gps_to_utc();
        // The whole seconds of the offset that the conversion used.
        let leaps = math::floor(gpst - utc + 0.5);
        let mjd = utc.to_mjd();
        if mjd <= first.mjd {
            return Some(extrapolate(&with_leaps(first, leaps), mjd));
        }
        if mjd < last.mjd {
            let after = self.records.partition_point(|r| r.mjd <= mjd);
            let pair = (
                self.records.get(after.wrapping_sub(1)),
                self.records.get(after),
            );
            if let (Some(before), Some(after)) = pair {
                let (before, after) = (with_leaps(before, leaps), with_leaps(after, leaps));
                return Some(interpolate(&before, &after, mjd));
            }
        }
        Some(extrapolate(&with_leaps(last, leaps), mjd))
    }
}

/// The record with UT1-UTC in the leap second count `leaps` (GPS time minus UTC, s). A
/// record of the same count stays bit for bit.
fn with_leaps(record: &EarthOrientationRecord, leaps: f64) -> EarthOrientationRecord {
    let mut record = *record;
    let own = Time::from_mjd(record.mjd).map_or(leaps, Time::gps_minus_utc);
    if own != leaps {
        record.ut1_utc += leaps - own;
    }
    record
}

fn extrapolate(record: &EarthOrientationRecord, mjd: f64) -> EarthOrientation {
    let days = mjd - record.mjd;
    EarthOrientation {
        xp: record.xp + record.xp_rate * days,
        yp: record.yp + record.yp_rate * days,
        ut1_utc: record.ut1_utc - record.lod * days,
        lod: record.lod,
    }
}

fn interpolate(
    before: &EarthOrientationRecord,
    after: &EarthOrientationRecord,
    mjd: f64,
) -> EarthOrientation {
    let a = (mjd - before.mjd) / (after.mjd - before.mjd);
    let between = |x: f64, y: f64| (1.0 - a) * x + a * y;
    EarthOrientation {
        xp: between(before.xp, after.xp),
        yp: between(before.yp, after.yp),
        ut1_utc: between(before.ut1_utc, after.ut1_utc),
        lod: between(before.lod, after.lod),
    }
}
